//! What a session writes after it's counted as watched
//! (catalog.md#peoples-data): the place it went back to, and its end again.

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use super::*;

#[tokio::test]
async fn a_session_marked_watched_still_keeps_a_position_before_ninety_percent() {
    let s = setup(None).await;
    let played = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &played, HOUR * 95 / 100, PlayState::Playing).await.unwrap();
    assert_eq!(s.times_watched().await, 1);
    s.later(2);
    s.report(sam_on(TV), &played, 1_800_000, PlayState::Paused).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(1_800_000), "seeked back, the position is kept");
    s.later(2);
    s.report(sam_on(TV), &played, HOUR * 97 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!((s.times_watched().await, s.resume_point(SAM).await), (1, None), "not watched twice, nor part way");
}

#[tokio::test]
async fn a_session_left_at_its_end_leaves_a_place_another_device_kept_since() {
    let s = setup(None).await;
    let tv = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &tv, HOUR * 96 / 100, PlayState::Paused).await.unwrap();
    let phone = s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(PHONE), &phone, 1_800_000, PlayState::Stopped).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &tv, HOUR * 97 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!(s.resume_point(SAM).await, Some(1_800_000));
}

#[tokio::test]
async fn the_end_reached_in_a_session_carrying_it_on_takes_the_place_away_too() {
    let s = setup(None).await;
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    for at in [HOUR * 95 / 100, 1_800_000] {
        s.later(2);
        s.report(sam_on(TV), &first, at, PlayState::Paused).await.unwrap();
    }
    assert_eq!(s.resume_point(SAM).await, Some(1_800_000));
    // Another track chosen, from the end.
    let request =
        PlayRequest { replaces: Some(first.session), start_ms: Some(HOUR * 95 / 100), ..s.request(plays_it_all()) };
    let next = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &next, HOUR * 97 / 100, PlayState::Stopped).await.unwrap();
    assert_eq!((s.times_watched().await, s.resume_point(SAM).await), (1, None));
}

#[tokio::test]
async fn a_session_its_sign_out_ends_writes_its_last_place_and_nothing_after() {
    // Signed out having gone back, then having reached the end again, each
    // a report after the last one written at once.
    for (back, last, kept) in [(1_800_000, 1_802_000, Some(1_802_000)), (3_239_000, 3_241_000, None)] {
        let s = setup(None).await;
        let sign_in = Uuid::from_u128(71);
        let mut request = s.request(plays_it_all());
        request.client.sign_in = Some(sign_in);
        let tv = s.playback.play(sam_on(TV), request).await.unwrap();
        for at in [HOUR * 95 / 100, back, last] {
            s.later(2);
            s.report(sam_on(TV), &tv, at, PlayState::Playing).await.unwrap();
        }
        assert_eq!(s.resume_point(SAM).await, Some(back), "the last report waits to be written");
        assert_eq!(s.playback.end_signed_out(&HashSet::from([sign_in])), 1);
        // Written in a task of its own.
        let written = async {
            while s.resume_point(SAM).await != kept {
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(Duration::from_secs(5), written).await.unwrap();

        let phone = s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
        s.later(2);
        s.report(sam_on(PHONE), &phone, 600_000, PlayState::Stopped).await.unwrap();
        let late = s.report(sam_on(TV), &tv, HOUR * 97 / 100, PlayState::Stopped).await;
        assert!(matches!(late, Err(PlayError::Gone)));
        s.playback.tick().await;
        assert_eq!((s.times_watched().await, s.resume_point(SAM).await), (1, Some(600_000)));
    }
}

const LATE: i64 = HOUR * 95 / 100;
const BACK: i64 = 1_800_000;

impl Setup {
    /// A play on the TV that counted as watched, then went back to [`BACK`].
    async fn went_back(&self) -> Played {
        let played = self.play(sam_on(TV), plays_it_all()).await.unwrap();
        for at in [LATE, BACK] {
            self.later(2);
            self.report(sam_on(TV), &played, at, PlayState::Paused).await.unwrap();
        }
        assert_eq!(self.watched().await, (1, Some(BACK)));
        played
    }

    /// Asks to play on `device`, changed by `with`, plays there a little,
    /// then to the end.
    async fn plays_to_the_end(&self, device: Uuid, with: impl FnOnce(&mut PlayRequest)) -> Played {
        let mut request = self.request(plays_it_all());
        with(&mut request);
        let played = self.playback.play(sam_on(device), request).await.unwrap();
        for (at, state) in
            [(played.start_ms, PlayState::Playing), (LATE, PlayState::Playing), (HOUR, PlayState::Stopped)]
        {
            self.later(2);
            self.report(sam_on(device), &played, at, state).await.unwrap();
        }
        played
    }

    /// How often it was watched, and where it resumes.
    async fn watched(&self) -> (i64, Option<i64>) {
        (self.times_watched().await, self.resume_point(SAM).await)
    }

    /// The plays History lists, and how many it says finished.
    async fn history(&self) -> (i64, i64) {
        self.playback.tick().await;
        sqlx::query_as("SELECT COUNT(*), IFNULL(SUM(finished), 0) FROM history")
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }
}

#[tokio::test]
async fn another_quality_or_track_after_going_back_isnt_another_viewing() {
    type Change = fn(&mut PlayRequest);
    let changes: [(&str, Change); 4] = [
        ("quality", |r| r.quality = Some(Quality::Fixed(QualityId::M4))),
        ("audio", |r| r.audio = Some(1)),
        ("subtitles", |r| r.subtitles = SubtitlesAsked::Off),
        ("made ready beside it", |r| r.keep_previous = true),
    ];
    for (what, change) in changes {
        let s = setup(Some(Fake::new(TOKEN))).await;
        let first = s.went_back().await;
        s.plays_to_the_end(TV, |r| {
            (r.replaces, r.start_ms) = (Some(first.session), Some(BACK));
            change(r);
        })
        .await;
        assert_eq!(s.watched().await, (1, None), "{what}");
        assert_eq!(s.history().await, (1, 1), "{what}: one play");
    }
}

#[tokio::test]
async fn a_change_asked_again_and_again_after_going_back_still_counts_once() {
    let s = setup(None).await;
    let mut last = s.went_back().await;
    for _ in 0..3 {
        let request = PlayRequest { replaces: Some(last.session), start_ms: Some(BACK), ..s.request(plays_it_all()) };
        s.later(2);
        last = s.playback.play(sam_on(TV), request).await.unwrap();
    }
    s.later(2);
    s.report(sam_on(TV), &last, HOUR, PlayState::Stopped).await.unwrap();
    assert_eq!(s.watched().await, (1, None));
}

#[tokio::test]
async fn a_change_right_after_the_end_was_reached_counts_it_once_whichever_writes_it() {
    // The end reached and not written yet, then back and another quality
    // made ready beside: the one before says where it is until that plays.
    for says_so in [true, false] {
        let s = setup(None).await;
        let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
        s.report(sam_on(TV), &first, LATE, PlayState::Playing).await.unwrap();
        let request = PlayRequest {
            replaces: Some(first.session),
            start_ms: Some(BACK),
            keep_previous: true,
            ..s.request(plays_it_all())
        };
        let next = s.playback.play(sam_on(TV), request).await.unwrap();
        s.later(2);
        if says_so {
            s.report(sam_on(TV), &first, BACK, PlayState::Playing).await.unwrap();
            s.later(2);
        }
        s.report(sam_on(TV), &next, BACK, PlayState::Playing).await.unwrap();
        s.later(2);
        s.report(sam_on(TV), &next, HOUR, PlayState::Stopped).await.unwrap();
        assert_eq!(s.watched().await, (1, None), "{says_so}");
    }
}

#[tokio::test]
async fn the_place_the_one_before_leaves_last_goes_at_the_end_too() {
    let s = setup(None).await;
    let first = s.went_back().await;
    let request = PlayRequest {
        replaces: Some(first.session),
        start_ms: Some(BACK),
        keep_previous: true,
        ..s.request(plays_it_all())
    };
    let next = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &first, BACK, PlayState::Playing).await.unwrap();
    s.later(5);
    s.report(sam_on(TV), &first, BACK + 5_000, PlayState::Playing).await.unwrap();
    // It plays: the one before ends, and writes where it was.
    s.later(2);
    s.report(sam_on(TV), &next, BACK + 7_000, PlayState::Playing).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &next, HOUR, PlayState::Stopped).await.unwrap();
    assert_eq!(s.watched().await, (1, None));
}

#[tokio::test]
async fn a_play_that_starts_again_by_itself_after_going_back_isnt_another_viewing() {
    // Tried again after its stream failed.
    let s = setup(None).await;
    let first = s.went_back().await;
    s.plays_to_the_end(TV, |r| (r.replaces, r.start_ms) = (Some(first.session), Some(BACK))).await;
    assert_eq!(s.watched().await, (1, None), "a retry");

    // Paused until its session ended, then played on, which names no
    // session; or the page opened again while it was still there.
    for paused in [true, false] {
        let s = setup(None).await;
        s.went_back().await;
        if paused {
            s.later(90);
            s.playback.tick().await;
            assert_eq!(s.playback.sessions(), 0);
        }
        s.plays_to_the_end(TV, |_| ()).await;
        assert_eq!(s.watched().await, (1, None), "{paused}");
    }
}

#[tokio::test]
async fn a_play_moved_to_a_cast_or_cast_again_after_going_back_isnt_another_viewing() {
    let s = setup(None).await;
    let first = s.went_back().await;
    // Moved: its queue goes along, and each try is a device of its own.
    let cast = s
        .playback
        .play(sam_on(LAPTOP), {
            let mut request = s.request(plays_it_all());
            (request.start_ms, request.queued.queue_from) = (Some(BACK), Some(first.session));
            request
        })
        .await
        .unwrap();
    s.later(2);
    s.report(sam_on(LAPTOP), &cast, BACK + 2_000, PlayState::Playing).await.unwrap();
    // Sent again to the device it plays on.
    s.plays_to_the_end(Uuid::from_u128(13), |r| (r.start_ms, r.carries) = (Some(BACK + 2_000), Some(cast.session)))
        .await;
    assert_eq!(s.watched().await, (1, None));
}

#[tokio::test]
async fn a_title_started_afresh_after_its_end_is_watched_again() {
    // On the same device: from the start, from its end card, from a queue
    // that has it twice, or cast again; the one before live or stopped.
    type Afresh = fn(&mut PlayRequest, Uuid);
    let ways: [(&str, Afresh); 4] = [
        ("from the start", |r, _| r.start_ms = Some(0)),
        ("no place to resume", |_, _| ()),
        ("next in its queue", |r, first| r.replaces = Some(first)),
        ("cast again", |r, first| (r.start_ms, r.carries) = (Some(0), Some(first))),
    ];
    for (what, afresh) in ways {
        for state in [PlayState::Paused, PlayState::Stopped] {
            let s = setup(None).await;
            let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
            s.later(2);
            s.report(sam_on(TV), &first, LATE, state).await.unwrap();
            assert_eq!(s.watched().await, (1, None));
            s.plays_to_the_end(TV, |r| afresh(r, first.session)).await;
            assert_eq!(s.watched().await, (2, None), "{what}, {state:?}");
        }
    }
    // Having gone back and stopped, from the start all the same.
    let s = setup(None).await;
    let first = s.went_back().await;
    s.later(2);
    s.report(sam_on(TV), &first, BACK, PlayState::Stopped).await.unwrap();
    s.plays_to_the_end(TV, |r| r.start_ms = Some(0)).await;
    assert_eq!(s.watched().await, (2, None));
}

#[tokio::test]
async fn a_change_in_a_second_viewing_doesnt_take_it_for_the_first() {
    let s = setup(None).await;
    // Counted, gone back, and stopped there.
    let first = s.went_back().await;
    s.later(2);
    s.report(sam_on(TV), &first, BACK, PlayState::Stopped).await.unwrap();
    // Afresh, then another track part way through.
    let request = PlayRequest { start_ms: Some(0), ..s.request(plays_it_all()) };
    let second = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &second, BACK, PlayState::Playing).await.unwrap();
    s.plays_to_the_end(TV, |r| (r.replaces, r.start_ms) = (Some(second.session), Some(BACK))).await;
    assert_eq!(s.watched().await, (2, None));
}

#[tokio::test]
async fn another_devices_viewing_after_going_back_counts_apart() {
    let s = setup(None).await;
    s.went_back().await;
    s.plays_to_the_end(PHONE, |r| r.start_ms = Some(BACK)).await;
    assert_eq!(s.times_watched().await, 2);
}

#[tokio::test]
async fn another_version_after_going_back_leaves_no_place_in_either_at_the_end() {
    let s = setup_files(None, &["Heat (1995).mkv", "Heat (1995) - Final Cut.mkv"], &[]).await;
    let copies: Vec<Uuid> =
        sqlx::query_scalar("SELECT id FROM copies ORDER BY edition_key").fetch_all(s.db.read()).await.unwrap();
    let final_cut = catalog::edition_key(Some("Final Cut"));
    let request = PlayRequest { copy: Some(copies[0]), start_ms: Some(0), ..s.request(plays_it_all()) };
    let first = s.playback.play(sam_on(TV), request).await.unwrap();
    for at in [LATE, BACK] {
        s.later(2);
        s.report(sam_on(TV), &first, at, PlayState::Playing).await.unwrap();
    }
    assert_eq!(s.watched().await, (1, Some(BACK)));
    s.plays_to_the_end(TV, |r| {
        (r.copy, r.replaces, r.start_ms) = (Some(copies[1]), Some(first.session), Some(BACK + 2_000));
    })
    .await;
    assert_eq!(s.watched().await, (1, None));
    assert!(s.catalog.progress(SAM, s.work, &final_cut).await.unwrap().is_none());
}

#[tokio::test]
async fn history_lists_a_play_opened_again_after_going_back_as_unfinished_until_its_end() {
    let s = setup(None).await;
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    for (at, state) in [(LATE, PlayState::Playing), (BACK, PlayState::Playing), (BACK, PlayState::Stopped)] {
        s.later(2);
        s.report(sam_on(TV), &first, at, state).await.unwrap();
    }
    assert_eq!(s.history().await, (1, 1), "it reached the end, whatever it went back to");
    let again = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &again, BACK, PlayState::Playing).await.unwrap();
    assert_eq!(s.history().await, (2, 1), "opened again, it hasn't yet");
    s.later(2);
    s.report(sam_on(TV), &again, HOUR, PlayState::Stopped).await.unwrap();
    assert_eq!((s.history().await, s.times_watched().await), ((2, 2), 1));
}

#[tokio::test]
async fn a_title_marked_unwatched_after_going_back_is_watched_again_at_its_end() {
    let unwatched = catalog::Mark::Unwatched;
    // In the session it counted in, or resumed in another.
    for resumed in [false, true] {
        let s = setup(None).await;
        let first = s.went_back().await;
        s.later(2);
        if resumed {
            s.report(sam_on(TV), &first, BACK, PlayState::Stopped).await.unwrap();
        }
        s.catalog.mark_watched(SAM, s.work, unwatched).await.unwrap();
        if resumed {
            s.plays_to_the_end(TV, |_| ()).await;
        } else {
            s.report(sam_on(TV), &first, LATE, PlayState::Playing).await.unwrap();
            // Marked at its end, it stays so as the credits run out.
            assert_eq!(s.watched().await, (1, None));
            s.catalog.mark_watched(SAM, s.work, unwatched).await.unwrap();
            s.later(20);
            s.report(sam_on(TV), &first, HOUR, PlayState::Stopped).await.unwrap();
        }
        assert_eq!(s.watched().await, (i64::from(resumed), None), "{resumed}");
    }
}

#[tokio::test]
async fn a_play_moved_to_a_device_that_has_the_title_goes_on_with_its_own_viewing() {
    let s = setup(None).await;
    let tv = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &tv, LATE, PlayState::Paused).await.unwrap();
    let phone = s.play(sam_on(PHONE), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(PHONE), &phone, BACK, PlayState::Playing).await.unwrap();
    s.plays_to_the_end(LAPTOP, |r| {
        (r.start_ms, r.carries, r.queued.queue_from) = (Some(BACK), Some(tv.session), Some(phone.session));
    })
    .await;
    assert_eq!(s.times_watched().await, 2);
}

#[tokio::test]
async fn a_title_shorter_than_a_minute_played_again_counts_again() {
    let s = setup(None).await;
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE copies SET duration = 50000").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let mut last = None;
    for _ in 0..2 {
        let request = PlayRequest { replaces: last, start_ms: Some(0), ..s.request(plays_it_all()) };
        let played = s.playback.play(sam_on(TV), request).await.unwrap();
        assert_eq!(played.duration_ms, Some(50_000));
        s.later(2);
        s.report(sam_on(TV), &played, 50_000, PlayState::Paused).await.unwrap();
        last = Some(played.session);
    }
    assert_eq!(s.times_watched().await, 2);
}

#[tokio::test]
async fn in_the_first_minute_another_track_goes_on_and_the_start_is_another_viewing() {
    for (start, times) in [(21_000, 1), (0, 2)] {
        let s = setup(None).await;
        let first = s.went_back().await;
        s.later(2);
        s.report(sam_on(TV), &first, 20_000, PlayState::Playing).await.unwrap();
        s.plays_to_the_end(TV, |r| (r.replaces, r.start_ms) = (Some(first.session), Some(start))).await;
        assert_eq!(s.watched().await, (times, None), "from {start}");
    }
}

#[tokio::test]
async fn history_says_a_play_reached_its_end_whichever_session_wrote_it() {
    let s = setup(None).await;
    let first = s.play(sam_on(TV), plays_it_all()).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &first, HOUR * 9 / 10 - 1_000, PlayState::Playing).await.unwrap();
    // On past ninety percent, not written yet, then another track there.
    s.later(2);
    s.report(sam_on(TV), &first, HOUR * 9 / 10 + 1_000, PlayState::Playing).await.unwrap();
    let request = PlayRequest {
        replaces: Some(first.session),
        start_ms: Some(HOUR * 9 / 10 + 2_000),
        ..s.request(plays_it_all())
    };
    let next = s.playback.play(sam_on(TV), request).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &next, BACK, PlayState::Playing).await.unwrap();
    s.later(2);
    s.report(sam_on(TV), &next, BACK, PlayState::Stopped).await.unwrap();
    assert_eq!((s.watched().await, s.history().await), ((1, Some(BACK)), (1, 1)));
}

/// A film whose file says it is an hour, its picture and sound over after
/// 40 minutes, is as long as those: it is watched and its place kept by
/// that, and a place past it is its start.
#[tokio::test]
async fn a_film_that_ends_before_its_file_is_watched_by_its_own_length() {
    let fake = Fake::new(TOKEN);
    *fake.film_ends.lock().unwrap() = Some(2_400_000);
    let s = setup(Some(fake)).await;
    let ask = PlayRequest { start_ms: Some(3_000_000), ..s.request(browser()) };
    let played = s.playback.play(sam_on(PHONE), ask).await.unwrap();
    assert_eq!((played.duration_ms, played.start_ms), (Some(2_400_000), 0));
    s.later(2);
    s.report(sam_on(PHONE), &played, 2_100_000, PlayState::Playing).await.unwrap();
    assert_eq!(s.times_watched().await, 0, "87 %");
    s.later(10);
    s.report(sam_on(PHONE), &played, 2_170_000, PlayState::Playing).await.unwrap();
    s.playback.tick().await;
    assert_eq!(s.times_watched().await, 1, "90 % of what there is");
}

/// Of a film in two parts, one's picture ends before its sound: both are
/// copied into fMP4, which plays it to its end, rather than converted for
/// being unalike.
#[tokio::test]
async fn parts_one_of_which_ends_in_sound_alone_are_all_copied_into_fmp4() {
    let fake = Fake::new(TOKEN);
    for end in ["cd1.mkv", "cd2.mkv"] {
        fake.videos.lock().unwrap().push((end.into(), "h264".into(), 1920, 1080));
    }
    for part in ["cd1.mkv", "cd2.mkv"] {
        *fake.ends.lock().unwrap() = vec![(part.into(), HOUR - 60_000, HOUR)];
        fake.jobs.lock().unwrap().clear();
        let s = two_parts(&fake).await;
        let played = s.play(sam_on(PHONE), browser()).await.unwrap();
        assert_eq!(played.method, Method::Remux, "{part}: {:?}", played.reasons);
        let jobs = fake.jobs.lock().unwrap().clone();
        let formats: Vec<_> = jobs.iter().map(|(_, job)| job.segment_format).collect();
        assert_eq!(formats, [transcoder_api::SegmentFormat::Fmp4; 2], "{part}");
    }
}

#[tokio::test]
async fn a_same_title_move_redirected_after_one_player_starts_keeps_the_original_history_row() {
    let s = setup(None).await;
    let p = &s.playback;
    let request = s.request(plays_it_all());
    let (a, b) = (sam_on(TV), sam_on(PHONE));
    let mut original = None;
    for step in 0..3 {
        let group = Uuid::from_u128(80 + step);
        let position = 90_000 + i64::try_from(step).unwrap() * 2000;
        let play =
            p.group_play(group, a, request.work, request.limits.access.clone(), Some(position), None).await.unwrap();
        let first = p.reserve_player(group, a, request.work, position);
        let second = p.reserve_player(group, b, request.work, position);
        p.prepare_group_queue(play);
        let one = p.play_synchronized(a, request.clone(), first).await.unwrap();
        let two = p.play_synchronized(b, request.clone(), second).await.unwrap();
        s.later(2);
        assert!(p.started_player(first, Some(one.session)));
        if step != 1 {
            assert!(p.started_player(second, Some(two.session)));
        }
        p.settle_group_moves();
        for ticket in [first, second] {
            p.player_position(ticket, Some(position), PlayState::Playing);
        }
        s.report(a, &one, position, PlayState::Playing).await.unwrap();
        p.tick().await;
        let rows = history_rows(&s).await;
        assert_eq!(rows.len(), 1, "after selection {step}: {rows:?}");
        assert_eq!(*original.get_or_insert(rows[0].0), rows[0].0);
        assert_eq!(rows[0].2, position - 90_000, "overlapping streams counted twice");
    }
    p.end_all().await;
    assert_eq!(s.history().await, (1, 0));
    assert_eq!(s.resume_point(SAM).await, Some(94_000));
}

async fn select(s: &Setup, group: Uuid, devices: &[Who]) -> Vec<Uuid> {
    let request = s.request(plays_it_all());
    let p = &s.playback;
    let play = p.group_play(group, devices[0], request.work, request.limits.access, Some(90_000), None).await.unwrap();
    let tickets = devices.iter().map(|&who| p.reserve_player(group, who, request.work, 90_000)).collect();
    p.prepare_group_queue(play);
    tickets
}

#[tokio::test]
async fn a_redirect_releases_the_intermediate_stream_in_either_load_order() {
    for order in [[0, 1, 2], [2, 1, 0]] {
        let s = setup(None).await;
        let p = &s.playback;
        let mut request = s.request(plays_it_all());
        request.limits.streams = 1;
        let devices = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        for step in 0..3 {
            let group = Uuid::from_u128(100 + step);
            let tickets = select(&s, group, &devices).await;
            for n in order {
                let played = p.play_synchronized(devices[n], request.clone(), tickets[n]).await.unwrap();
                if step != 1 || n != 2 {
                    assert!(p.started_player(tickets[n], Some(played.session)));
                }
            }
            p.settle_group_moves();
            if step == 0 {
                let changer = playback::Changer::Own { device: "Remote".into() };
                p.queue_add(group, &changer, &[request.work], playback::At::Last).await.unwrap();
            }
            if step == 2 {
                assert_eq!(p.queue(group).await.unwrap().next.len(), 1);
            }
            assert_eq!(p.streams_of(SAM, Uuid::nil()).len(), 1);
            s.later(2);
        }
    }
}

#[tokio::test]
async fn an_added_player_can_continue_the_queue_after_the_original_players_leave() {
    for redirect in [false, true] {
        let s = setup(None).await;
        let p = &s.playback;
        let request = s.request(plays_it_all());
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let source = Uuid::from_u128(121);
        let dest = Uuid::from_u128(122);
        let final_group = Uuid::from_u128(123);
        for (who, ticket) in [a, b].into_iter().zip(select(&s, source, &[a, b]).await) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            assert!(p.started_player(ticket, Some(played.session)));
        }
        let changer = playback::Changer::Own { device: "Remote".into() };
        p.queue_add(source, &changer, &[request.work], playback::At::Last).await.unwrap();
        let tickets = select(&s, dest, &[a, b, c]).await;
        for (who, &ticket) in [a, b, c].into_iter().zip(&tickets) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            if who != b {
                assert!(p.started_player(ticket, Some(played.session)));
            }
        }
        if redirect {
            for (who, ticket) in [c, a, b].into_iter().zip(select(&s, final_group, &[c, a, b]).await) {
                let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
                assert!(p.started_player(ticket, Some(played.session)));
            }
        } else {
            p.release_player(tickets[0]);
            p.disconnect_player(tickets[1]);
        }
        p.settle_group_moves();
        let winner = if redirect { final_group } else { dest };
        assert_eq!(p.queue(winner).await.unwrap().next.len(), 1);
        assert!(p.group_queue_version(source).is_none());
    }
}

#[tokio::test]
async fn a_fallback_and_its_replacement_cannot_split_at_the_stream_limit() {
    for first in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let mut request = s.request(plays_it_all());
        request.limits.streams = 1;
        let [a, b] = [sam_on(TV), sam_on(PHONE)];
        p.play(a, request.clone()).await.unwrap();
        let tickets = select(&s, Uuid::from_u128(124), &[a, b]).await;
        if first {
            p.play_synchronized(a, request.clone(), tickets[0]).await.unwrap();
        }
        let two = p.play_synchronized(b, request.clone(), tickets[1]).await.unwrap();
        assert!(p.started_player(tickets[1], Some(two.session)));
        p.release_player(tickets[0]);
        p.settle_group_moves();
        assert_eq!(p.streams_of(SAM, Uuid::nil()), [two.session]);
    }
}

#[tokio::test]
async fn a_redirect_keeps_the_first_deadline_even_before_it_loads() {
    for load in [false, true] {
        let s = setup(None).await;
        let p = &s.playback;
        let request = s.request(plays_it_all());
        let a = sam_on(TV);
        let old = p.play(a, request.clone()).await.unwrap();
        let first = select(&s, Uuid::from_u128(125), &[a]).await[0];
        p.play_synchronized(a, request.clone(), first).await.unwrap();
        s.later(20);
        let next = select(&s, Uuid::from_u128(126), &[a]).await[0];
        assert_eq!(p.live().iter().map(|s| s.id).collect::<Vec<_>>(), [old.session]);
        p.tick().await;
        s.report(a, &old, 1000, PlayState::Playing).await.unwrap();
        if load {
            p.play_synchronized(a, request, next).await.unwrap();
        }
        s.later(11);
        p.tick().await;
        assert!(matches!(s.report(a, &old, 2000, PlayState::Playing).await, Err(PlayError::Gone)));
    }
}

#[tokio::test]
async fn a_paused_source_continues_history_while_another_player_is_still_loading() {
    for streams in [1, 3] {
        let s = setup(None).await;
        let p = &s.playback;
        let mut request = s.request(plays_it_all());
        request.limits.streams = streams;
        let [a, b] = [sam_on(TV), sam_on(PHONE)];
        let old = select(&s, Uuid::from_u128(127), &[a, b]).await;
        for (who, ticket) in [a, b].into_iter().zip(old) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            assert!(p.started_player(ticket, Some(played.session)));
            p.player_position(ticket, Some(90_000), PlayState::Playing);
            s.report(who, &played, 90_000, PlayState::Playing).await.unwrap();
            p.player_position(ticket, None, PlayState::Paused);
            s.report(who, &played, 90_000, PlayState::Paused).await.unwrap();
        }
        p.tick().await;
        let row = history_rows(&s).await[0].0;
        let tickets = select(&s, Uuid::from_u128(128), &[a, b]).await;
        let one = p.play_synchronized(a, request, tickets[0]).await.unwrap();
        assert!(p.started_player(tickets[0], Some(one.session)));
        for position in [90_000, 100_000] {
            p.player_position(tickets[0], Some(position), PlayState::Playing);
            s.report(a, &one, position, PlayState::Playing).await.unwrap();
            if position == 90_000 {
                s.later(10);
            }
        }
        p.end_all().await;
        assert!(p.reserved_session(tickets[1]).is_none());
        let rows = history_rows(&s).await;
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!((rows[0].0, rows[0].2), (row, 10_000));
        assert!(rows[0].3.is_some());
        assert_eq!(s.resume_point(SAM).await, Some(100_000));
    }
}

#[tokio::test]
async fn a_returning_player_writes_progress_again_after_a_same_title_split() {
    for independent in [false, true] {
        let s = setup(None).await;
        let p = &s.playback;
        let request = s.request(plays_it_all());
        let [a, b] = [sam_on(TV), sam_on(PHONE)];
        let source = Uuid::from_u128(129);
        let (original, ticket) = if independent {
            (s.play(a, plays_it_all()).await.unwrap(), None)
        } else {
            let tickets = select(&s, source, &[a, b]).await;
            let one = p.play_synchronized(a, request.clone(), tickets[0]).await.unwrap();
            let two = p.play_synchronized(b, request.clone(), tickets[1]).await.unwrap();
            assert!(p.started_player(tickets[0], Some(one.session)));
            assert!(p.started_player(tickets[1], Some(two.session)));
            p.player_position(tickets[0], Some(90_000), PlayState::Playing);
            (one, Some(tickets[0]))
        };
        s.report(a, &original, 90_000, PlayState::Playing).await.unwrap();
        s.later(2);
        let next = select(&s, Uuid::from_u128(130), &[a, b]).await;
        p.play_synchronized(a, request.clone(), next[0]).await.unwrap();
        let moved = p.play_synchronized(b, request, next[1]).await.unwrap();
        assert!(p.started_player(next[1], Some(moved.session)));
        p.player_position(next[1], Some(92_000), PlayState::Playing);
        s.report(b, &moved, 92_000, PlayState::Playing).await.unwrap();
        p.release_player(next[0]);
        p.settle_group_moves();
        if let Some(ticket) = ticket {
            assert!(p.started_player(ticket, Some(original.session)));
            p.player_position(ticket, Some(120_000), PlayState::Playing);
        }
        s.report(a, &original, 120_000, PlayState::Playing).await.unwrap();
        p.tick().await;
        let rows = history_rows(&s).await;
        assert_eq!(rows.len(), 2, "{rows:?}");
        assert!(rows.iter().all(|r| r.3.is_none()));
        let positions: Vec<i64> =
            sqlx::query_scalar("SELECT position FROM history ORDER BY position").fetch_all(s.db.read()).await.unwrap();
        assert_eq!(positions, [92_000, 120_000]);
    }
}

#[tokio::test]
async fn a_peer_waiting_after_its_fallback_expires_cannot_block_up_next() {
    let s = setup(None).await;
    let p = &s.playback;
    let request = s.request(plays_it_all());
    let devices = [sam_on(TV), sam_on(PHONE)];
    let old = Uuid::from_u128(140);
    let new = Uuid::from_u128(141);
    for group in [old, new] {
        let tickets = select(&s, group, &devices).await;
        for (i, &who) in devices.iter().enumerate() {
            let played = p.play_synchronized(who, request.clone(), tickets[i]).await.unwrap();
            if i == 0 || group == old {
                assert!(p.started_player(tickets[i], Some(played.session)));
            }
        }
        if group == old {
            let changer = playback::Changer::Own { device: "Remote".into() };
            p.queue_add(old, &changer, &[request.work], playback::At::Last).await.unwrap();
        }
    }
    p.settle_group_moves();
    assert!(p.group_queue_version(new).is_none());
    s.later(31);
    p.tick().await;
    p.settle_group_moves();
    assert_eq!(p.queue(new).await.unwrap().next.len(), 1);
}

#[tokio::test]
async fn an_unplayed_peer_of_an_abandoned_attempt_cannot_return() {
    let s = setup(None).await;
    let p = &s.playback;
    let request = s.request(plays_it_all());
    let devices = [sam_on(TV), sam_on(PHONE)];
    let previous = s.play(devices[0], plays_it_all()).await.unwrap();
    let first = select(&s, Uuid::from_u128(142), &devices).await;
    for (&who, &ticket) in devices.iter().zip(&first) {
        p.play_synchronized(who, request.clone(), ticket).await.unwrap();
    }
    let next = select(&s, Uuid::from_u128(143), &devices).await;
    for ticket in next {
        p.release_player(ticket);
    }
    p.settle_group_moves();
    for ticket in first {
        assert_eq!(p.reserved_session(ticket), None);
    }
    assert_eq!(p.streams_of(SAM, Uuid::nil()), [previous.session]);
}

#[tokio::test]
async fn a_new_first_player_can_continue_the_stream_and_history_but_has_its_own_queue() {
    let s = setup(None).await;
    let p = &s.playback;
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let old = Uuid::from_u128(144);
    let new = Uuid::from_u128(145);
    for (group, devices) in [(old, vec![a, b]), (new, vec![c, a, b])] {
        for (who, ticket) in devices.iter().copied().zip(select(&s, group, &devices).await) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            assert!(p.started_player(ticket, Some(played.session)));
            p.player_position(ticket, Some(90_000), PlayState::Playing);
            s.report(who, &played, 90_000, PlayState::Playing).await.unwrap();
        }
        p.settle_group_moves();
        if group == old {
            let changer = playback::Changer::Own { device: "Remote".into() };
            p.queue_add(old, &changer, &[request.work], playback::At::Last).await.unwrap();
        }
        s.later(2);
        p.tick().await;
        assert_eq!(history_rows(&s).await.len(), 1);
    }
    assert!(p.queue(new).await.unwrap().next.is_empty());
    assert_eq!(p.streams_of(SAM, Uuid::nil()).len(), 1);
}

#[tokio::test]
async fn a_group_restarting_a_finished_film_counts_another_viewing() {
    let s = setup(None).await;
    let p = &s.playback;
    let request = s.request(plays_it_all());
    let devices = [sam_on(TV), sam_on(PHONE)];
    for count in 1..=2 {
        let group = Uuid::from_u128(150 + count);
        let play =
            p.group_play(group, devices[0], request.work, request.limits.access.clone(), Some(0), None).await.unwrap();
        let tickets = devices.map(|who| p.reserve_player(group, who, request.work, 0));
        p.prepare_group_queue(play);
        for (who, ticket) in devices.into_iter().zip(tickets) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            assert!(p.started_player(ticket, Some(played.session)));
            p.player_position(ticket, Some(0), PlayState::Playing);
            s.report(who, &played, 0, PlayState::Playing).await.unwrap();
        }
        p.settle_group_moves();
        s.later(2);
        for ticket in tickets {
            p.player_position(ticket, Some(HOUR), PlayState::Paused);
            let id = p.reserved_session(ticket).unwrap().unwrap();
            p.report(
                SAM,
                id,
                Report { position_ms: HOUR, state: PlayState::Paused, measures: Default::default(), touched: false },
            )
            .await
            .unwrap();
        }
        p.tick().await;
        assert_eq!(s.times_watched().await, i64::try_from(count).unwrap());
    }
}

#[tokio::test]
async fn a_failed_partial_move_does_not_consume_a_devices_staged_list() {
    let s = setup(None).await;
    let p = &s.playback;
    let request = s.request(plays_it_all());
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let first = select(&s, Uuid::from_u128(155), &[a, b]).await;
    for (who, ticket) in [a, b].into_iter().zip(first) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
    }
    let _ = p
        .queue_for_device(SAM, TV, "Remote", &[request.work], request.limits.access.clone(), playback::At::Next)
        .await
        .unwrap();
    let next = Uuid::from_u128(156);
    for ticket in select(&s, next, &[a, c]).await {
        p.release_player(ticket);
    }
    p.end_group_queue(next);
    let one = p.play(a, request).await.unwrap();
    assert_eq!(p.queue(one.session).await.unwrap().next.len(), 1);
}

#[tokio::test]
async fn a_late_player_inherits_up_next_even_when_every_original_player_leaves_before_it_starts() {
    for joined in [false, true] {
        let s = setup(None).await;
        let p = &s.playback;
        let request = s.request(plays_it_all());
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let old = Uuid::from_u128(157);
        let new = Uuid::from_u128(158);
        for (who, ticket) in [a, b].into_iter().zip(select(&s, old, &[a, b]).await) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            assert!(p.started_player(ticket, Some(played.session)));
        }
        let changer = playback::Changer::Own { device: "Remote".into() };
        p.queue_add(old, &changer, &[request.work], playback::At::Last).await.unwrap();
        let tickets = if joined {
            let mut tickets = select(&s, new, &[a, b]).await;
            tickets.push(p.reserve_player(new, c, request.work, 90_000));
            tickets
        } else {
            select(&s, new, &[a, b, c]).await
        };
        for &ticket in &tickets[..2] {
            p.disconnect_player(ticket);
            p.settle_group_moves();
        }
        p.end_group_queue(old);
        let one = p.play_synchronized(c, request, tickets[2]).await.unwrap();
        assert!(p.started_player(tickets[2], Some(one.session)));
        p.settle_group_moves();
        assert_eq!(p.queue(new).await.unwrap().next.len(), 1);
    }
}

#[tokio::test]
async fn a_peer_with_an_independent_play_closes_its_own_history_row_when_it_moves() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b] = [sam_on(TV), sam_on(PHONE)];
    for who in [a, b] {
        let old = s.play(who, plays_it_all()).await.unwrap();
        s.report(who, &old, 90_000, PlayState::Playing).await.unwrap();
    }
    p.tick().await;
    assert_eq!(history_rows(&s).await.len(), 2);
    let tickets = select(&s, Uuid::from_u128(159), &[a, b]).await;
    let moved = p.play_synchronized(b, s.request(plays_it_all()), tickets[1]).await.unwrap();
    assert!(p.started_player(tickets[1], Some(moved.session)));
    p.release_player(tickets[0]);
    p.settle_group_moves();
    p.end_all().await;
    p.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().all(|r| r.3.is_some()), "{rows:?}");
}

#[tokio::test]
async fn changing_the_title_of_a_waiting_selection_can_release_its_stream_and_keep_its_list() {
    let s = setup(None).await;
    let p = &s.playback;
    let devices = [sam_on(TV), sam_on(PHONE)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let _ = p
        .queue_for_device(SAM, TV, "Remote", &[request.work], request.limits.access.clone(), playback::At::Next)
        .await
        .unwrap();
    let old = Uuid::from_u128(160);
    let next = Uuid::from_u128(161);
    for group in [old, next] {
        for (who, ticket) in devices.into_iter().zip(select(&s, group, &devices).await) {
            let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
            if group == next {
                assert!(p.started_player(ticket, Some(played.session)));
            }
        }
    }
    p.settle_group_moves();
    assert_eq!(p.queue(next).await.unwrap().next.len(), 1);
}

#[tokio::test]
async fn a_staged_list_stays_with_the_owner_if_only_a_new_player_starts() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    for (who, ticket) in [a, b].into_iter().zip(select(&s, Uuid::from_u128(162), &[a, b]).await) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
    }
    let _ = p
        .queue_for_device(SAM, TV, "Remote", &[request.work], request.limits.access.clone(), playback::At::Next)
        .await
        .unwrap();
    let next = Uuid::from_u128(163);
    let tickets = select(&s, next, &[a, b, c]).await;
    p.release_player(tickets[0]);
    p.release_player(tickets[1]);
    p.settle_group_moves();
    let peer = p.play_synchronized(c, request.clone(), tickets[2]).await.unwrap();
    assert!(p.started_player(tickets[2], Some(peer.session)));
    p.settle_group_moves();
    assert!(p.queue(next).await.unwrap().next.is_empty());
    let own = p.play(a, request).await.unwrap();
    assert_eq!(p.queue(own.session).await.unwrap().next.len(), 1);
}

#[tokio::test]
async fn a_peer_start_keeps_the_owners_list_pending_until_the_owner_starts_or_leaves() {
    for joins in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b] = [sam_on(TV), sam_on(PHONE)];
        let request = s.request(plays_it_all());
        let _ = p
            .queue_for_device(SAM, TV, "Remote", &[request.work], request.limits.access.clone(), playback::At::Next)
            .await
            .unwrap();
        let next = Uuid::from_u128(171);
        let tickets = select(&s, next, &[a, b]).await;
        let peer = p.play_synchronized(b, request.clone(), tickets[1]).await.unwrap();
        assert!(p.started_player(tickets[1], Some(peer.session)));
        p.settle_group_moves();
        if joins {
            let owner = p.play_synchronized(a, request.clone(), tickets[0]).await.unwrap();
            assert!(p.started_player(tickets[0], Some(owner.session)));
        } else {
            p.release_player(tickets[0]);
        }
        p.settle_group_moves();
        assert_eq!(p.queue(next).await.unwrap().next.len(), usize::from(joins));
        if !joins {
            let solo = p.play(a, request).await.unwrap();
            assert_eq!(p.queue(solo.session).await.unwrap().next.len(), 1);
        }
    }
}

#[tokio::test]
async fn returning_to_independent_play_saves_progress_while_an_added_player_waits() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let solo = s.play(a, plays_it_all()).await.unwrap();
    s.report(a, &solo, 90_000, PlayState::Playing).await.unwrap();
    let tickets = select(&s, Uuid::from_u128(177), &[a, b, c]).await;
    let peer = p.play_synchronized(b, s.request(plays_it_all()), tickets[1]).await.unwrap();
    assert!(p.started_player(tickets[1], Some(peer.session)));
    p.release_player(tickets[0]);
    p.release_player(tickets[1]);
    p.settle_group_moves();
    p.tick().await;
    s.later(2);
    s.report(a, &solo, 130_000, PlayState::Playing).await.unwrap();
    p.tick().await;
    assert_eq!(s.resume_point(SAM).await, Some(130_000));
}

async fn returned_members_move_again(streams: usize) {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = streams;
    let source = Uuid::from_u128(172);
    let first = Uuid::from_u128(173);
    let next = Uuid::from_u128(174);
    for (who, ticket) in [a, b].into_iter().zip(select(&s, source, &[a, b]).await) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
    }
    let changer = playback::Changer::Own { device: "Remote".into() };
    p.queue_add(source, &changer, &[request.work], playback::At::Last).await.unwrap();
    let tickets = select(&s, first, &[a, b, c]).await;
    for &ticket in &tickets[..2] {
        p.release_player(ticket);
        p.settle_group_moves();
    }
    for (who, ticket) in [a, b].into_iter().zip(select(&s, next, &[a, b]).await) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
        p.settle_group_moves();
    }
    if streams == 1 {
        assert_eq!(p.queue(next).await.unwrap().next.len(), 1);
        return;
    }
    let late = p.play_synchronized(c, request, tickets[2]).await.unwrap();
    assert!(p.started_player(tickets[2], Some(late.session)));
    p.settle_group_moves();
    let lengths = (p.queue(next).await.unwrap().next.len(), p.queue(first).await.unwrap().next.len());
    assert_eq!(lengths, (1, 0));
}

#[tokio::test]
async fn decision_a_late_addition_cannot_take_the_returned_players_queue() {
    returned_members_move_again(3).await;
}

#[tokio::test]
async fn decision_the_returned_players_can_move_again_at_capacity() {
    returned_members_move_again(1).await;
}

#[tokio::test]
async fn decision_an_independent_second_player_can_redirect_its_own_list() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let changer = playback::Changer::Own { device: "Remote".into() };
    for who in [a, b] {
        let old = p.play(who, request.clone()).await.unwrap();
        p.queue_add(old.session, &changer, &[request.work], playback::At::Last).await.unwrap();
    }
    let first = select(&s, Uuid::from_u128(175), &[a, b]).await;
    for (who, ticket) in [a, b].into_iter().zip(first) {
        p.play_synchronized(who, request.clone(), ticket).await.unwrap();
    }
    let next = Uuid::from_u128(176);
    for (who, ticket) in [b, c].into_iter().zip(select(&s, next, &[b, c]).await) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
        p.settle_group_moves();
    }
    assert_eq!(p.queue(next).await.unwrap().next.len(), 1);
}

#[tokio::test]
async fn decision_correcting_a_whole_selection_before_it_starts_keeps_the_source() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let source = Uuid::from_u128(178);
    let next = Uuid::from_u128(180);
    for (who, ticket) in [a, b].into_iter().zip(select(&s, source, &[a, b]).await) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
    }
    let changer = playback::Changer::Own { device: "Remote".into() };
    p.queue_add(source, &changer, &[request.work], playback::At::Last).await.unwrap();
    select(&s, Uuid::from_u128(179), &[c, a, b]).await;
    for (who, ticket) in [a, b].into_iter().zip(select(&s, next, &[a, b]).await) {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
    }
    p.settle_group_moves();
    assert_eq!(p.queue(next).await.unwrap().next.len(), 1);
}

#[tokio::test]
async fn decision_switching_partners_leaves_a_running_peers_history_row_with_that_peer() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let old = s.play(a, plays_it_all()).await.unwrap();
    s.report(a, &old, 90_000, PlayState::Playing).await.unwrap();
    let first = select(&s, Uuid::from_u128(181), &[a, b]).await;
    let peer = p.play_synchronized(b, request.clone(), first[1]).await.unwrap();
    assert!(p.started_player(first[1], Some(peer.session)));
    p.player_position(first[1], Some(120_000), PlayState::Playing);
    s.report(b, &peer, 120_000, PlayState::Playing).await.unwrap();
    p.tick().await;
    let row = history_rows(&s).await[0].0;
    let next = select(&s, Uuid::from_u128(182), &[a, c]).await;
    let one = p.play_synchronized(a, request, next[0]).await.unwrap();
    assert!(p.started_player(next[0], Some(one.session)));
    p.player_position(next[0], Some(140_000), PlayState::Playing);
    s.report(a, &one, 140_000, PlayState::Playing).await.unwrap();
    s.later(2);
    assert!(p.started_player(first[1], Some(peer.session)));
    p.player_position(first[1], Some(122_000), PlayState::Playing);
    s.report(b, &peer, 122_000, PlayState::Playing).await.unwrap();
    p.tick().await;
    let position: i64 =
        sqlx::query_scalar("SELECT position FROM history WHERE id=?1").bind(row).fetch_one(s.db.read()).await.unwrap();
    assert_eq!(position, 122_000);
}

#[tokio::test]
async fn decision_a_previous_partner_cannot_take_an_independent_list_when_the_owner_moves_second() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let old = s.play(a, plays_it_all()).await.unwrap();
    let changer = playback::Changer::Own { device: "Remote".into() };
    p.queue_add(old.session, &changer, &[request.work], playback::At::Last).await.unwrap();
    let first = Uuid::from_u128(183);
    let initial = select(&s, first, &[a, b]).await;
    let next = select(&s, Uuid::from_u128(184), &[c, a]).await;
    for (who, ticket) in [(a, next[1]), (c, next[0]), (b, initial[1])] {
        let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
        assert!(p.started_player(ticket, Some(played.session)));
        p.settle_group_moves();
    }
    assert!(p.queue(first).await.unwrap().next.is_empty());
}

async fn start_player(p: &Playback, who: Who, request: &PlayRequest, ticket: Uuid) -> Played {
    let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
    assert!(p.started_player(ticket, Some(played.session)));
    played
}

async fn queued_pair(s: &Setup, request: &PlayRequest, source: Uuid) -> Uuid {
    queued_players(s, request, source).await.0
}

async fn queued_players(s: &Setup, request: &PlayRequest, source: Uuid) -> (Uuid, Vec<Uuid>) {
    let p = &s.playback;
    let pair = [sam_on(TV), sam_on(PHONE)];
    let tickets = select(s, source, &pair).await;
    for (who, ticket) in pair.into_iter().zip(tickets.iter().copied()) {
        let played = start_player(p, who, request, ticket).await;
        p.player_position(ticket, Some(90_000), PlayState::Playing);
        s.report(who, &played, 90_000, PlayState::Playing).await.unwrap();
    }
    let changer = playback::Changer::Own { device: "Remote".into() };
    let queue = p.queue_add(source, &changer, &[request.work], playback::At::Last).await.unwrap();
    p.tick().await;
    (queue.next[0].id, tickets)
}

async fn assert_only_owner(p: &Playback, groups: &[Uuid], entry: Uuid, owner: Uuid) {
    for _ in 0..2 {
        p.settle_group_moves();
        let mut owners = Vec::new();
        for &group in groups {
            if p.group_queue_version(group).is_some() {
                for item in p.queue(group).await.unwrap().next {
                    assert_eq!(item.id, entry);
                    owners.push(group);
                }
            }
        }
        assert_eq!(owners, [owner]);
    }
}

#[tokio::test]
async fn split_selections_keep_the_first_continuing_original_unless_a_player_returns() {
    #[derive(Clone, Copy)]
    enum Outcome {
        Start,
        Return,
        Disconnect,
    }
    use Outcome::*;
    // A and B move to the first destination. B corrects to a separate
    // one before confirming. C joins the first one and starts on either
    // side of the split. A return wins, then the earliest surviving
    // original, then the last player C.
    for first in [Start, Return, Disconnect] {
        for second in [Start, Return, Disconnect] {
            for reverse in [false, true] {
                let s = setup(None).await;
                let p = &s.playback;
                let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
                let groups = [200, 201, 202].map(Uuid::from_u128);
                let [source, one, two] = groups;
                let request = s.request(plays_it_all());
                let entry = queued_pair(&s, &request, source).await;
                let row = history_rows(&s).await[0].0;
                let tickets = select(&s, one, &[a, b]).await;
                let late = p.reserve_player(one, c, request.work, 90_000);
                let stale = p.play_synchronized(b, request.clone(), tickets[1]).await.unwrap();
                let next = select(&s, two, &[b]).await[0];
                assert!(!p.started_player(tickets[1], Some(stale.session)));
                let mut order = [(a, tickets[0], first), (b, next, second), (c, late, Start)];
                if reverse {
                    order.reverse();
                }
                for (who, ticket, outcome) in order {
                    let mut played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
                    if who == b {
                        let retry = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
                        assert!(!p.started_player(ticket, Some(played.session)));
                        played = retry;
                    }
                    match outcome {
                        Start => {
                            assert!(p.started_player(ticket, Some(played.session)));
                            let position = if who == b { 130_000 } else { 110_000 };
                            p.player_position(ticket, Some(position), PlayState::Playing);
                            s.report(who, &played, position, PlayState::Playing).await.unwrap();
                        }
                        Return => p.release_player(ticket),
                        Disconnect => p.disconnect_player(ticket),
                    }
                    p.settle_group_moves();
                    assert!(p.streams_of(SAM, Uuid::nil()).len() <= request.limits.streams);
                }
                let owner = match (first, second) {
                    (Return, _) | (_, Return) => source,
                    (Start, _) | (_, Disconnect) => one,
                    (Disconnect, Start) => two,
                };
                assert_only_owner(p, &groups, entry, owner).await;
                p.tick().await;
                if matches!((first, second), (Start, Start)) {
                    let rows: Vec<(Uuid, i64)> = sqlx::query_as("SELECT id, position FROM history ORDER BY position")
                        .fetch_all(s.db.read())
                        .await
                        .unwrap();
                    assert_eq!(rows.len(), 2, "{rows:?}");
                    assert_eq!(rows[0], (row, 110_000));
                    assert_eq!(rows[1].1, 130_000);
                }
            }
        }
    }
}

#[tokio::test]
async fn complete_redirects_follow_confirmed_players_across_two_changes_of_mind() {
    for streams in [1, 3] {
        for load in [false, true] {
            for reverse in [false, true] {
                let s = setup(None).await;
                let p = &s.playback;
                let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
                let mut request = s.request(plays_it_all());
                request.limits.streams = streams;
                let groups = [210, 211, 212, 213].map(Uuid::from_u128);
                let [source, one, two, three] = groups;
                let entry = queued_pair(&s, &request, source).await;
                let tickets = select(&s, one, &[a, b, c]).await;
                if load {
                    let played = p.play_synchronized(a, request.clone(), tickets[0]).await.unwrap();
                    assert!(p.started_player(tickets[0], Some(played.session)));
                    p.settle_group_moves();
                }
                let attempt = select(&s, two, &[b, a]).await;
                let stale = p.play_synchronized(b, request.clone(), attempt[0]).await.unwrap();
                let mut order = [a, b];
                if reverse {
                    order.reverse();
                }
                let final_tickets = select(&s, three, &order).await;
                assert!(!p.started_player(attempt[0], Some(stale.session)));
                for (who, ticket) in order.into_iter().zip(final_tickets) {
                    let played = p.play_synchronized(who, request.clone(), ticket).await.unwrap();
                    assert!(p.started_player(ticket, Some(played.session)));
                    p.settle_group_moves();
                    assert!(p.streams_of(SAM, Uuid::nil()).len() <= streams);
                }
                assert_only_owner(p, &groups, entry, three).await;
                let late = p.play_synchronized(c, request.clone(), tickets[2]).await;
                if streams == 1 {
                    assert!(matches!(late, Err(PlayError::LimitReached { .. })));
                    p.release_player(tickets[2]);
                } else {
                    assert!(p.started_player(tickets[2], Some(late.unwrap().session)));
                }
                assert_only_owner(p, &groups, entry, three).await;
            }
        }
    }
}

#[tokio::test]
async fn only_a_confirmed_joiner_can_keep_the_source_queue() {
    for streams in [1, 3] {
        for joins in [false, true] {
            let s = setup(None).await;
            let p = &s.playback;
            let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
            let groups = [220, 221].map(Uuid::from_u128);
            let [source, destination] = groups;
            let mut request = s.request(plays_it_all());
            request.limits.streams = streams;
            let entry = queued_pair(&s, &request, source).await;
            let join = p.reserve_player(source, c, request.work, 90_000);
            if joins {
                let peer = p.play_synchronized(c, request.clone(), join).await.unwrap();
                assert!(p.started_player(join, Some(peer.session)));
            }
            let next = select(&s, destination, &[a, b]).await;
            for (who, ticket) in [a, b].into_iter().zip(next) {
                let play = p.play_synchronized(who, request.clone(), ticket).await;
                if streams == 1 && joins {
                    assert!(matches!(play, Err(PlayError::LimitReached { .. })));
                    p.release_player(ticket);
                } else {
                    assert!(p.started_player(ticket, Some(play.unwrap().session)));
                }
                p.settle_group_moves();
                assert!(p.streams_of(SAM, Uuid::nil()).len() <= streams);
            }
            if !joins {
                let late = p.play_synchronized(c, request, join).await;
                if streams == 1 {
                    assert!(matches!(late, Err(PlayError::LimitReached { .. })));
                    p.release_player(join);
                } else {
                    assert!(p.started_player(join, Some(late.unwrap().session)));
                    assert!(p.queue(source).await.unwrap().next.is_empty());
                }
            }
            assert_only_owner(p, &groups, entry, if joins { source } else { destination }).await;
        }
    }
}

#[tokio::test]
async fn another_profiles_pending_player_cannot_hold_a_history_writer() {
    let s = setup(None).await;
    let p = &s.playback;
    let a = sam_on(TV);
    let b = Who { profile: ALEX, device: PHONE };
    let c = sam_on(LAPTOP);
    let request = s.request(plays_it_all());
    let [source, first, second] = [230, 231, 232].map(Uuid::from_u128);
    for (who, ticket) in [a, b].into_iter().zip(select(&s, source, &[a, b]).await) {
        let played = start_player(p, who, &request, ticket).await;
        p.player_position(ticket, Some(90_000), PlayState::Playing);
        s.report(who, &played, 90_000, PlayState::Playing).await.unwrap();
    }
    p.tick().await;
    let before = history_rows(&s).await;
    assert_eq!(before.len(), 2);
    let one = select(&s, first, &[a, b]).await;
    let two = select(&s, second, &[c, b]).await;
    for (who, ticket, position) in [(b, two[1], 130_000), (a, one[0], 110_000)] {
        let played = start_player(p, who, &request, ticket).await;
        p.player_position(ticket, Some(position), PlayState::Playing);
        s.report(who, &played, position, PlayState::Playing).await.unwrap();
        p.settle_group_moves();
    }
    p.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 2, "{rows:?}");
    assert!(rows.iter().all(|r| r.3.is_none() && before.iter().any(|old| old.0 == r.0)));
    assert_eq!(s.resume_point(ALEX).await, Some(130_000));
    assert_eq!(s.resume_point(SAM).await, Some(110_000));
}

#[tokio::test]
async fn a_late_join_cannot_release_an_independent_stream_for_a_peer() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let old = p.play(c, request.clone()).await.unwrap();
    let group = Uuid::from_u128(240);
    let first = select(&s, group, &[a, b]).await[0];
    let join = p.reserve_player(group, c, request.work, 90_000);
    assert!(matches!(p.play_synchronized(a, request, first).await, Err(PlayError::LimitReached { .. })));
    p.release_player(join);
    assert_eq!(p.streams_of(SAM, Uuid::nil()), [old.session]);
}

#[tokio::test]
async fn the_writer_follows_a_split_after_a_return_or_disconnect() {
    for returns in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let groups = [241, 242, 243].map(Uuid::from_u128);
        let [source, one, two] = groups;
        let entry = queued_pair(&s, &request, source).await;
        let row = history_rows(&s).await[0].0;
        let first = select(&s, one, &[a, b]).await;
        let mut active = None;
        let second = if returns {
            active = Some(start_player(p, a, &request, first[0]).await);
            let tickets = select(&s, two, &[a, b]).await;
            p.release_player(tickets[0]);
            tickets[1]
        } else {
            let tickets = select(&s, two, &[b, c]).await;
            p.disconnect_player(first[0]);
            tickets[0]
        };
        p.settle_group_moves();
        let moved = start_player(p, b, &request, second).await;
        p.player_position(second, Some(140_000), PlayState::Playing);
        s.report(b, &moved, 140_000, PlayState::Playing).await.unwrap();
        if let Some(played) = active {
            assert!(p.started_player(first[0], Some(played.session)));
            p.player_position(first[0], Some(120_000), PlayState::Playing);
            s.report(a, &played, 120_000, PlayState::Playing).await.unwrap();
        }
        assert_only_owner(p, &groups, entry, if returns { one } else { two }).await;
        p.tick().await;
        let position: i64 = sqlx::query_scalar("SELECT position FROM history WHERE id=?1")
            .bind(row)
            .fetch_one(s.db.read())
            .await
            .unwrap();
        assert_eq!(position, if returns { 120_000 } else { 140_000 });
    }
}

#[tokio::test]
async fn an_inherited_original_keeps_its_rights_until_it_starts_or_leaves() {
    for stays in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let mut request = s.request(plays_it_all());
        request.limits.streams = 1;
        let groups = [244, 245, 246].map(Uuid::from_u128);
        let [source, one, two] = groups;
        let entry = queued_pair(&s, &request, source).await;
        let first = select(&s, one, &[a, b]).await;
        start_player(p, a, &request, first[0]).await;
        assert_only_owner(p, &groups, entry, one).await;
        if stays {
            request.limits.streams = 3;
            let next = select(&s, two, &[a, c]).await;
            start_player(p, a, &request, next[0]).await;
            p.settle_group_moves();
            start_player(p, b, &request, first[1]).await;
            assert_only_owner(p, &groups, entry, one).await;
        } else {
            p.disconnect_player(first[0]);
            let next = select(&s, two, &[b, c]).await;
            start_player(p, b, &request, next[0]).await;
            assert_only_owner(p, &groups, entry, two).await;
        }
    }
}

#[tokio::test]
async fn a_group_without_a_claim_cannot_cancel_another_groups_queue() {
    for independent in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let groups = [247, 248, 249].map(Uuid::from_u128);
        let [source, one, two] = groups;
        let entry = queued_pair(&s, &request, source).await;
        if independent {
            let old = p.play(c, request.clone()).await.unwrap();
            let changer = playback::Changer::Own { device: "Other".into() };
            let own = p.queue_add(old.session, &changer, &[request.work], playback::At::Last).await.unwrap().next[0].id;
            let first = select(&s, one, &[a, b]).await;
            let second = select(&s, two, &[c, b]).await;
            p.settle_group_moves();
            for (who, ticket) in [(a, first[0]), (c, second[0]), (b, second[1])] {
                start_player(p, who, &request, ticket).await;
                p.settle_group_moves();
            }
            assert_eq!(p.queue(one).await.unwrap().next[0].id, entry);
            assert_eq!(p.queue(two).await.unwrap().next[0].id, own);
        } else {
            let first = select(&s, one, &[c, a, b]).await;
            let second = select(&s, two, &[a]).await;
            start_player(p, a, &request, second[0]).await;
            start_player(p, b, &request, first[2]).await;
            assert_only_owner(p, &groups, entry, two).await;
        }
    }
}

#[tokio::test]
async fn a_confirmed_joiner_can_lead_a_complete_correction() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let groups = [250, 251, 252].map(Uuid::from_u128);
    let [source, one, two] = groups;
    let entry = queued_pair(&s, &request, source).await;
    select(&s, one, &[a, b]).await;
    let join = p.reserve_player(source, c, request.work, 90_000);
    start_player(p, c, &request, join).await;
    for (who, ticket) in [c, a, b].into_iter().zip(select(&s, two, &[c, a, b]).await) {
        start_player(p, who, &request, ticket).await;
        p.settle_group_moves();
    }
    assert_only_owner(p, &groups, entry, two).await;
}

#[tokio::test]
async fn a_first_devices_own_list_survives_two_complete_corrections() {
    for staged in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let groups = [253, 254, 255, 256].map(Uuid::from_u128);
        let [source, one, two, three] = groups;
        if staged {
            p.play(a, request.clone()).await.unwrap();
            let _ = p
                .queue_for_device(
                    SAM,
                    LAPTOP,
                    "Remote",
                    &[request.work],
                    request.limits.access.clone(),
                    playback::At::Next,
                )
                .await
                .unwrap();
        } else {
            let initial = select(&s, source, &[a, b]).await;
            for (who, ticket) in [a, b].into_iter().zip(initial) {
                start_player(p, who, &request, ticket).await;
            }
        }
        let pair = if staged { [c, a] } else { [a, c] };
        let first = select(&s, one, &pair).await;
        start_player(p, c, &request, first[usize::from(!staged)]).await;
        p.settle_group_moves();
        if !staged {
            let changer = playback::Changer::Own { device: "Remote".into() };
            p.queue_add(one, &changer, &[request.work], playback::At::Last).await.unwrap();
        }
        if !staged {
            select(&s, two, &pair).await;
        }
        let last = select(&s, three, &pair).await;
        for (who, ticket) in pair.into_iter().zip(last).rev() {
            start_player(p, who, &request, ticket).await;
            p.settle_group_moves();
        }
        assert_eq!(p.queue(three).await.unwrap().next.len(), 1, "staged={staged}");
    }
}

#[tokio::test]
async fn an_addition_cannot_decide_between_two_originals_when_their_fallback_ends() {
    for addition_first in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let groups = [260, 261, 262].map(Uuid::from_u128);
        let [source, one, two] = groups;
        let entry = queued_pair(&s, &request, source).await;
        let first = select(&s, one, &[a, b, c]).await;
        let waiting = p.play_synchronized(a, request.clone(), first[0]).await.unwrap();
        let second = select(&s, two, &[b]).await;
        start_player(p, b, &request, second[0]).await;
        s.later(31);
        p.tick().await;
        if addition_first {
            start_player(p, c, &request, first[2]).await;
            p.settle_group_moves();
            assert!(p.group_queue_version(two).is_none());
        }
        assert!(p.started_player(first[0], Some(waiting.session)));
        p.settle_group_moves();
        if !addition_first {
            start_player(p, c, &request, first[2]).await;
        }
        assert_only_owner(p, &groups, entry, one).await;
    }
}

#[tokio::test]
async fn a_loaded_joiner_keeps_its_stream_until_it_withdraws() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let groups = [263, 264].map(Uuid::from_u128);
    let [source, one] = groups;
    let entry = queued_pair(&s, &request, source).await;
    let join = p.reserve_player(source, c, request.work, 90_000);
    let joining = p.play_synchronized(c, request.clone(), join).await.unwrap();
    let tickets = select(&s, one, &[a, b]).await;
    assert!(matches!(p.play_synchronized(a, request.clone(), tickets[0]).await, Err(PlayError::LimitReached { .. })));
    assert_eq!(p.reserved_session(join), Some(Some(joining.session)));
    p.release_player(join);
    for (who, ticket) in [a, b].into_iter().zip(tickets) {
        start_player(p, who, &request, ticket).await;
        p.settle_group_moves();
    }
    assert_only_owner(p, &groups, entry, one).await;
}

#[tokio::test]
async fn a_complete_retry_can_still_name_the_original_queue_after_a_failed_load_at_capacity() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b] = [sam_on(TV), sam_on(PHONE)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let groups = [265, 266, 267].map(Uuid::from_u128);
    let [source, one, two] = groups;
    let entry = queued_pair(&s, &request, source).await;
    let first = select(&s, one, &[a, b]).await;
    p.play_synchronized(b, request.clone(), first[1]).await.unwrap();
    p.release_player(first[0]);
    p.settle_group_moves();
    for (who, ticket) in [a, b].into_iter().zip(select(&s, two, &[a, b]).await) {
        start_player(p, who, &request, ticket).await;
        p.settle_group_moves();
    }
    assert_only_owner(p, &groups, entry, two).await;
}

#[tokio::test]
async fn a_departing_addition_leaves_the_originals_their_history_row() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let groups = [268, 269].map(Uuid::from_u128);
    let [source, one] = groups;
    let entry = queued_pair(&s, &request, source).await;
    let row = history_rows(&s).await[0].0;
    let tickets = select(&s, one, &[a, b, c]).await;
    start_player(p, c, &request, tickets[2]).await;
    p.disconnect_player(tickets[2]);
    p.settle_group_moves();
    for (who, ticket) in [a, b].into_iter().zip(tickets) {
        let played = start_player(p, who, &request, ticket).await;
        p.player_position(ticket, Some(120_000), PlayState::Playing);
        s.report(who, &played, 120_000, PlayState::Playing).await.unwrap();
        p.settle_group_moves();
    }
    assert_only_owner(p, &groups, entry, one).await;
    p.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 1, "{rows:?}");
    assert_eq!(rows[0].0, row);
    assert!(rows[0].3.is_none());
}

async fn confirm_at(s: &Setup, who: Who, request: &PlayRequest, ticket: Uuid, position: i64) {
    let p = &s.playback;
    let played = start_player(p, who, request, ticket).await;
    p.player_position(ticket, Some(position), PlayState::Playing);
    s.report(who, &played, position, PlayState::Playing).await.unwrap();
    p.settle_group_moves();
}

#[tokio::test]
async fn overlapping_sources_cannot_send_the_same_row_to_two_live_plays() {
    for again in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let [source, one, two, three] = [270, 271, 272, 273].map(Uuid::from_u128);
        queued_pair(&s, &request, source).await;
        let row = history_rows(&s).await[0].0;
        let first = select(&s, one, &[c, a, b]).await;
        confirm_at(&s, c, &request, first[0], 100_000).await;
        if again {
            confirm_at(&s, a, &request, first[1], 100_000).await;
        }
        s.later(3);
        let players = [c, a, b];
        let second = select(&s, two, &players[..if again { 3 } else { 2 }]).await;
        confirm_at(&s, c, &request, second[0], 110_000).await;
        s.later(4);
        if again {
            let last = select(&s, three, &[a, b, c]).await;
            confirm_at(&s, a, &request, last[0], 120_000).await;
        } else {
            confirm_at(&s, b, &request, first[2], 120_000).await;
        }
        p.tick().await;
        let rows = history_rows(&s).await;
        if again {
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(rows[0].0, row);
            assert!(rows[0].2 >= 7000, "{rows:?}");
        } else {
            let positions: Vec<(Uuid, i64)> =
                sqlx::query_as("SELECT id, position FROM history WHERE ended IS NULL ORDER BY position")
                    .fetch_all(s.db.read())
                    .await
                    .unwrap();
            assert_eq!(positions.len(), 2, "{positions:?}");
            assert_eq!(positions[0], (row, 110_000));
            assert_eq!(positions[1].1, 120_000);
        }
    }
}

#[tokio::test]
async fn a_departed_additions_writer_can_return_or_follow_a_complete_correction() {
    for (returns, loaded) in [(true, true), (true, false), (false, true), (false, false)] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let groups = [274, 275, 276].map(Uuid::from_u128);
        let [source, one, two] = groups;
        let (entry, previous) = queued_players(&s, &request, source).await;
        let row = history_rows(&s).await[0].0;
        let first = select(&s, one, &[a, b, c]).await;
        confirm_at(&s, c, &request, first[2], 100_000).await;
        // An idle reservation still left in the group is not a writer.
        let d = sam_on(Uuid::from_u128(13));
        let idle = p.reserve_player(one, d, request.work, 90_000);
        if loaded {
            p.play_synchronized(d, request.clone(), idle).await.unwrap();
        }
        p.disconnect_player(first[2]);
        p.settle_group_moves();
        if returns {
            for ticket in &first[..2] {
                p.release_player(*ticket);
            }
            p.settle_group_moves();
            for ticket in previous {
                assert!(p.started_player(ticket, p.reserved_session(ticket).unwrap()));
                p.player_position(ticket, Some(120_000), PlayState::Playing);
            }
        } else {
            let second = select(&s, two, &[a, b]).await;
            for (who, ticket) in [a, b].into_iter().zip(second) {
                confirm_at(&s, who, &request, ticket, 120_000).await;
            }
        }
        assert_only_owner(p, &groups, entry, if returns { source } else { two }).await;
        p.release_player(idle);
        p.tick().await;
        let rows = history_rows(&s).await;
        assert_eq!(rows.len(), 1, "returns={returns} {rows:?}");
        assert_eq!(rows[0].0, row);
        assert!(rows[0].3.is_none(), "{rows:?}");
    }
}

#[tokio::test]
async fn a_device_that_left_can_lead_with_its_own_staged_list() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b] = [sam_on(TV), sam_on(PHONE)];
    let request = s.request(plays_it_all());
    let [source, one] = [277, 278].map(Uuid::from_u128);
    let (entry, previous) = queued_players(&s, &request, source).await;
    p.disconnect_player(previous[0]);
    let _ = p
        .queue_for_device(SAM, TV, "Remote", &[request.work], request.limits.access.clone(), playback::At::Next)
        .await
        .unwrap();
    for (who, ticket) in [a, b].into_iter().zip(select(&s, one, &[a, b]).await) {
        confirm_at(&s, who, &request, ticket, 120_000).await;
    }
    let next = p.queue(one).await.unwrap().next;
    assert_eq!(next.len(), 1);
    assert_ne!(next[0].id, entry);
}

#[tokio::test]
async fn an_earlier_addition_cannot_win_a_contest_against_the_last_original() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c, d] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP), sam_on(Uuid::from_u128(13))];
    let request = s.request(plays_it_all());
    let groups = [279, 280, 281].map(Uuid::from_u128);
    let [source, one, two] = groups;
    let entry = queued_pair(&s, &request, source).await;
    let first = select(&s, one, &[a, b, c]).await;
    let second = select(&s, two, &[b, d]).await;
    let waiting = p.play_synchronized(b, request.clone(), second[0]).await.unwrap();
    confirm_at(&s, c, &request, first[2], 100_000).await;
    confirm_at(&s, d, &request, second[1], 110_000).await;
    p.disconnect_player(first[0]);
    s.later(31);
    p.tick().await;
    p.settle_group_moves();
    assert!(p.started_player(second[0], Some(waiting.session)));
    assert_only_owner(p, &groups, entry, two).await;
}

#[tokio::test]
async fn another_profiles_loaded_join_does_not_spend_the_originals_stream_limit() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b] = [sam_on(TV), sam_on(PHONE)];
    let c = Who { profile: ALEX, device: LAPTOP };
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let [source, one] = [282, 283].map(Uuid::from_u128);
    queued_pair(&s, &request, source).await;
    let join = p.reserve_player(source, c, request.work, 90_000);
    let joining = p.play_synchronized(c, request.clone(), join).await.unwrap();
    let next = select(&s, one, &[a, b]).await;
    start_player(p, a, &request, next[0]).await;
    assert_eq!(p.reserved_session(join), Some(Some(joining.session)));
    assert_eq!(p.streams_of(ALEX, Uuid::nil()), [joining.session]);
}

#[tokio::test]
async fn a_split_keeps_the_row_already_shown_when_the_other_play_ends() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let groups = [284, 285, 286].map(Uuid::from_u128);
    let [source, one, two] = groups;
    let entry = queued_pair(&s, &request, source).await;
    let row = history_rows(&s).await[0].0;
    let first = select(&s, one, &[a, b]).await;
    let second = select(&s, two, &[b, c]).await;
    confirm_at(&s, b, &request, second[0], 120_000).await;
    p.tick().await;
    let split = history_rows(&s).await.into_iter().find(|r| r.0 != row).unwrap().0;
    p.disconnect_player(first[0]);
    assert_only_owner(p, &groups, entry, two).await;
    p.tick().await;
    let rows = history_rows(&s).await;
    assert_eq!(rows.len(), 2);
    assert!(rows.iter().any(|r| r.0 == split && r.3.is_none()));
    assert!(rows.iter().any(|r| r.0 == row && r.3.is_some()));
}

async fn history_position(s: &Setup, row: Uuid) -> (i64, Option<i64>) {
    sqlx::query_as("SELECT position, ended FROM history WHERE id = ?1").bind(row).fetch_one(s.db.read()).await.unwrap()
}

#[tokio::test]
async fn a_restored_solo_writer_is_protected_from_a_later_addition() {
    for settle in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, c, d] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let solo = p.play(a, request.clone()).await.unwrap();
        s.report(a, &solo, 90_000, PlayState::Playing).await.unwrap();
        p.tick().await;
        let row = history_rows(&s).await[0].0;
        let first = select(&s, Uuid::from_u128(287), &[c, a]).await;
        confirm_at(&s, c, &request, first[0], 100_000).await;
        let second = select(&s, Uuid::from_u128(288), &[c, d]).await;
        p.disconnect_player(second[0]);
        p.release_player(first[1]);
        if settle {
            p.settle_group_moves();
            s.later(2);
        }
        s.report(a, &solo, 120_000, PlayState::Playing).await.unwrap();
        p.tick().await;
        assert_eq!(history_position(&s, row).await, (120_000, None));
        confirm_at(&s, d, &request, second[1], 140_000).await;
        p.tick().await;
        assert_eq!(history_position(&s, row).await, (120_000, None));
        assert_eq!(history_rows(&s).await.len(), 2);
    }
}

#[tokio::test]
async fn a_loaded_join_is_not_a_return_after_every_original_disconnects() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c, d] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP), sam_on(Uuid::from_u128(13))];
    let request = s.request(plays_it_all());
    let [source, one] = [289, 290].map(Uuid::from_u128);
    queued_pair(&s, &request, source).await;
    let row = history_rows(&s).await[0].0;
    let join = p.reserve_player(source, d, request.work, 90_000);
    p.play_synchronized(d, request.clone(), join).await.unwrap();
    let first = select(&s, one, &[a, b, c]).await;
    confirm_at(&s, c, &request, first[2], 100_000).await;
    for ticket in first.into_iter().rev() {
        p.disconnect_player(ticket);
    }
    p.settle_group_moves();
    p.tick().await;
    let (position, ended) = history_position(&s, row).await;
    assert_eq!(position, 100_000);
    assert!(ended.is_some());
}

#[tokio::test]
async fn changing_quality_during_selection_keeps_the_live_writer_and_time_played() {
    for redirects in [true, false] {
        let s = setup(None).await;
        let p = &s.playback;
        let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
        let request = s.request(plays_it_all());
        let old = p.play(a, request.clone()).await.unwrap();
        s.report(a, &old, 90_000, PlayState::Playing).await.unwrap();
        p.tick().await;
        let row = history_rows(&s).await[0].0;
        let first = select(&s, Uuid::from_u128(291), &[a, c]).await;
        let mut change = request.clone();
        change.replaces = Some(old.session);
        let new = p.play(a, change).await.unwrap();
        s.report(a, &new, 100_000, PlayState::Playing).await.unwrap();
        s.later(5);
        if redirects {
            let second = select(&s, Uuid::from_u128(292), &[a, b]).await;
            confirm_at(&s, a, &request, second[0], 110_000).await;
            s.later(4);
            p.tick().await;
            let rows = history_rows(&s).await;
            assert_eq!(rows.len(), 1);
            assert_eq!((rows[0].0, rows[0].2, rows[0].3), (row, 9000, None));
        } else {
            confirm_at(&s, c, &request, first[1], 110_000).await;
            s.report(a, &new, 120_000, PlayState::Playing).await.unwrap();
            p.tick().await;
            assert_eq!(history_position(&s, row).await, (120_000, None));
            assert_eq!(history_rows(&s).await.len(), 2);
        }
    }
}

#[tokio::test]
async fn a_returning_original_can_continue_in_the_intermediate_group() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let request = s.request(plays_it_all());
    let [source, one, two] = [293, 294, 295].map(Uuid::from_u128);
    queued_pair(&s, &request, source).await;
    let row = history_rows(&s).await[0].0;
    let first = select(&s, one, &[a, b]).await;
    confirm_at(&s, a, &request, first[0], 100_000).await;
    let second = select(&s, two, &[c, a, b]).await;
    confirm_at(&s, c, &request, second[0], 110_000).await;
    p.disconnect_player(second[0]);
    p.release_player(second[1]);
    p.disconnect_player(second[2]);
    p.settle_group_moves();
    assert!(p.started_player(first[0], p.reserved_session(first[0]).unwrap()));
    p.player_position(first[0], Some(120_000), PlayState::Playing);
    p.tick().await;
    assert_eq!(history_rows(&s).await.len(), 1);
    assert_eq!(history_position(&s, row).await, (120_000, None));
}

#[tokio::test]
async fn a_skip_in_another_group_cannot_hold_a_returning_plays_history() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, c] = [sam_on(TV), sam_on(PHONE)];
    let request = s.request(plays_it_all());
    let old = p.play(a, request.clone()).await.unwrap();
    s.report(a, &old, 90_000, PlayState::Playing).await.unwrap();
    p.tick().await;
    let row = history_rows(&s).await[0].0;
    let first = select(&s, Uuid::from_u128(296), &[c, a]).await;
    confirm_at(&s, c, &request, first[0], 100_000).await;
    p.renew_player(first[0], Uuid::from_u128(900), 0).unwrap();
    p.release_player(first[1]);
    p.settle_group_moves();
    s.later(2);
    s.report(a, &old, 120_000, PlayState::Playing).await.unwrap();
    p.tick().await;
    assert_eq!(history_position(&s, row).await, (120_000, None));
    assert_eq!(history_rows(&s).await.len(), 1);
}

#[tokio::test]
async fn a_complete_retry_retains_a_list_after_forced_release_or_timeout() {
    for convert in [false, true] {
        let s = setup(convert.then(|| Fake::new(TOKEN))).await;
        let p = &s.playback;
        let [a, b] = [sam_on(TV), sam_on(PHONE)];
        let mut request = s.request(if convert { browser() } else { plays_it_all() });
        request.limits.streams = 3;
        if convert {
            p.set_settings(playback::Settings { streams: Some(2), video_conversions: Some(2), ..Default::default() })
                .await
                .unwrap();
        }
        let groups = [297, 298, 299].map(Uuid::from_u128);
        let [source, one, two] = groups;
        let (entry, previous) = queued_players(&s, &request, source).await;
        if convert {
            // Give the second receiver its own output so both slots are full.
            let mut other = request.clone();
            other.profile = one_size();
            other.replaces = p.reserved_session(previous[1]).unwrap();
            start_player(p, b, &other, previous[1]).await;
            assert_eq!(p.conversions_now(), (2, 2));
        }
        let first = select(&s, one, &[a, b]).await;
        p.play_synchronized(a, request.clone(), first[0]).await.unwrap();
        if !convert {
            s.later(31);
            p.tick().await;
        }
        assert!(p.reserved_session(previous[0]).is_none());
        p.release_player(first[0]);
        p.settle_group_moves();
        for (who, ticket) in [a, b].into_iter().zip(select(&s, two, &[a, b]).await) {
            confirm_at(&s, who, &request, ticket, 120_000).await;
        }
        assert_only_owner(p, &groups, entry, two).await;
    }
}

#[tokio::test]
async fn an_inherited_owner_can_retry_after_a_second_release_at_capacity() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b, c] = [sam_on(TV), sam_on(PHONE), sam_on(LAPTOP)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let groups = [300, 301, 302, 303].map(Uuid::from_u128);
    let [source, one, two, three] = groups;
    let entry = queued_pair(&s, &request, source).await;
    let first = select(&s, one, &[a, b, c]).await;
    confirm_at(&s, c, &request, first[2], 100_000).await;
    assert_only_owner(p, &groups, entry, one).await;
    let second = select(&s, two, &[a, b, c]).await;
    p.play_synchronized(b, request.clone(), second[1]).await.unwrap();
    p.release_player(second[0]);
    p.settle_group_moves();
    for (who, ticket) in [a, b, c].into_iter().zip(select(&s, three, &[a, b, c]).await) {
        confirm_at(&s, who, &request, ticket, 120_000).await;
    }
    assert_only_owner(p, &groups, entry, three).await;
}

#[tokio::test]
async fn a_displaced_device_that_plays_independently_gives_up_its_retry() {
    let s = setup(None).await;
    let p = &s.playback;
    let [a, b] = [sam_on(TV), sam_on(PHONE)];
    let mut request = s.request(plays_it_all());
    request.limits.streams = 1;
    let [source, one, two] = [304, 305, 306].map(Uuid::from_u128);
    let entry = queued_pair(&s, &request, source).await;
    let first = select(&s, one, &[a, b]).await;
    p.play_synchronized(b, request.clone(), first[1]).await.unwrap();
    p.release_player(first[0]);
    p.settle_group_moves();
    request.limits.streams = 3;
    let solo = p.play(a, request.clone()).await.unwrap();
    s.report(a, &solo, 90_000, PlayState::Playing).await.unwrap();
    s.report(a, &solo, 90_000, PlayState::Stopped).await.unwrap();
    let _ = p
        .queue_for_device(SAM, TV, "Remote", &[request.work], request.limits.access.clone(), playback::At::Next)
        .await
        .unwrap();
    for (who, ticket) in [a, b].into_iter().zip(select(&s, two, &[a, b]).await) {
        confirm_at(&s, who, &request, ticket, 120_000).await;
    }
    let next = p.queue(two).await.unwrap().next;
    assert_eq!(next.len(), 1);
    assert_ne!(next[0].id, entry);
}
