//! A file of two episodes plays once where a list, a season or a show has
//! both right after each other, and wherever they come in one shuffled
//! (playback.md#the-queue). Which file plays goes by the copy that does.

use super::*;

/// S1E2 and S1E1 in files of their own, beside the one that has both.
const SECOND: &str = "Ted Lasso (2020)/Season 1/Ted Lasso S01E02.mp4";
const FIRST: &str = "Ted Lasso (2020)/Season 1/Ted Lasso S01E01.mp4";

impl Server {
    async fn queued(&self, session: &str, body: Value) -> Value {
        let uri = format!("/api/v1/playback/{session}/queue");
        let added = self.send("sam", Method::POST, &uri, Some(body)).await;
        assert_eq!(added.status(), StatusCode::OK);
        json(added).await
    }

    async fn cleared(&self, session: &str) {
        let uri = format!("/api/v1/playback/{session}/queue");
        assert_eq!(self.send("sam", Method::DELETE, &uri, None).await.status(), StatusCode::OK);
    }

    /// Plays `work` and says its session.
    async fn plays(&self, work: Uuid, more: Value) -> String {
        self.play(work, more).await["session"].as_str().unwrap().to_owned()
    }

    async fn source(&self, session: &str) -> Vec<Uuid> {
        works(&self.queue(session).await["source"]["next"])
    }

    async fn up_next(&self, session: &str) -> Vec<Uuid> {
        works(&self.queue(session).await["next"])
    }

    /// `work`'s copy that's a file of its own, or in the double file.
    async fn copy_of(&self, work: Uuid, double: bool) -> Uuid {
        sqlx::query_scalar(
            "SELECT c.id FROM copies c JOIN copy_parts p ON p.copy_id = c.id JOIN files f ON f.id = p.file_id
             WHERE c.work_id = ?1 AND (f.path LIKE '%E01-E02%') = ?2",
        )
        .bind(work)
        .bind(double)
        .fetch_one(self.db.read())
        .await
        .unwrap()
    }

    async fn season1(&self) -> Uuid {
        sqlx::query_scalar(r#"SELECT id FROM works WHERE parent_id = ?1 AND "index" = 1"#)
            .bind(self.show)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    async fn first_season(&self) -> [Uuid; 4] {
        [self.episode(1, 1).await, self.episode(1, 2).await, self.episode(1, 3).await, self.episode(1, 5).await]
    }
}

fn from(kind: &str, id: Uuid, at: usize) -> Value {
    json!({ "from": { "kind": kind, "id": id, "at": at } })
}

#[tokio::test]
async fn a_list_with_both_of_a_files_episodes_plays_it_once() {
    let s = server().await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let both = s.playlist("Both", &[e1, e2, e3]).await;
    let turned = s.playlist("Turned", &[e3, e2, e1, e5]).await;
    let session = s.plays(e1, from("playlist", both, 0)).await;
    assert_eq!(s.source(&session).await, [e3]);
    // What's played near the end is what the list shows.
    let near = s.report(&session, LENGTH - 20_000).await;
    assert_eq!(near["next"]["entry"]["work"], e3.to_string(), "{near}");
    // The other way round, and further down than what plays.
    let session = s.plays(e3, from("playlist", turned, 0)).await;
    assert_eq!(s.source(&session).await, [e2, e5]);
    let session = s.plays(e2, from("playlist", turned, 1)).await;
    assert_eq!(s.source(&session).await, [e5]);
    // The second picked itself: it plays, and the list goes on after it.
    let session = s.plays(e2, from("playlist", both, 1)).await;
    assert_eq!(s.source(&session).await, [e3]);

    // Put in Up next whole, and taken out and put back.
    let added = s.queued(&session, json!({ "works": [both], "at": "last" })).await;
    assert_eq!(works(&added["next"]), [e1, e3]);
    s.cleared(&session).await;
    let back = s.queued(&session, json!({ "works": works(&added["next"]), "at": "last" })).await;
    assert_eq!(works(&back["next"]), [e1, e3]);
}

#[tokio::test]
async fn a_file_put_twice_or_apart_in_a_list_plays_where_it_is() {
    let s = server().await;
    let [e1, e2, e3, _] = s.first_season().await;
    let apart = s.playlist("Apart", &[e1, e3, e2]).await;
    let twice = s.playlist("Twice", &[e1, e1, e2, e3]).await;
    let session = s.plays(e1, from("playlist", apart, 0)).await;
    assert_eq!(s.source(&session).await, [e3, e2]);
    let added = s.queued(&session, json!({ "works": [apart], "at": "last" })).await;
    assert_eq!(works(&added["next"]), [e1, e3, e2]);
    // The title between them in Up next already is still between them.
    s.cleared(&session).await;
    s.queued(&session, json!({ "works": [e3], "at": "last" })).await;
    assert_eq!(s.source(&session).await, [e2]);
    s.cleared(&session).await;

    let session = s.plays(e1, from("playlist", twice, 0)).await;
    assert_eq!(s.source(&session).await, [e1, e3]);
    // Each added by itself is put in as it's asked for, and goes once its file plays.
    let added = s.queued(&session, json!({ "works": [e2], "at": "next" })).await;
    assert_eq!(works(&added["next"]), [e2]);
    let again = s.plays(e1, json!({ "replaces": session })).await;
    assert_eq!(s.up_next(&again).await, [e2], "the same play carried on takes nothing out");
}

#[tokio::test]
async fn an_episode_with_a_file_of_its_own_isnt_played_again_after_the_double_file() {
    let s = server_with(&[SECOND]).await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let s2e1 = s.episode(2, 1).await;
    let show = json!({ "from": { "kind": "show", "id": s.show } });
    let session = s.plays(e1, show.clone()).await;
    assert_eq!(s.source(&session).await, [e3, e5, s2e1]);
    // From a special it's still ahead of, and through a rewatch.
    s.watched(SAM.profile, e1).await;
    assert_eq!(s.source(&session).await, [e3, e5, s2e1]);
    // Played by its own file, it goes on after it.
    let own = s.copy_of(e2, false).await;
    let mut body = show;
    body["copy"] = json!(own);
    let session = s.plays(e2, body).await;
    assert_eq!(s.source(&session).await, [e3, e5, s2e1]);

    // A collection's, by its rule.
    let rule = json!({ "version": 1, "kind": "episode", "match": { "all": [] }, "sort": { "by": "released" } });
    let new = catalog::NewCollection {
        library: s.library,
        title: "In order".into(),
        summary: None,
        rule: Some(catalog::SmartRule::parse(&rule).unwrap()),
        works: Vec::new(),
        builtin: None,
        kept_by: None,
    };
    let list = s.catalog.add_collection(new).await.unwrap().id;
    let everything = catalog::Access::everything();
    let items = s.catalog.list_items(&everything, SAM.profile, catalog::ListKind::Collection, list).await.unwrap();
    let mut items = items.unwrap().works;
    assert!(items.windows(2).any(|two| two == [e1, e2] || two == [e2, e1]), "{items:?}");
    let first = *items.iter().find(|id| [e1, e2].contains(id)).unwrap();
    let session = s.plays(first, from("collection", list, items.iter().position(|id| *id == first).unwrap())).await;
    items.drain(..items.iter().position(|id| *id == first).unwrap() + 1);
    let after: Vec<Uuid> = items.into_iter().filter(|id| first != e1 || *id != e2).take(3).collect();
    assert_eq!(s.source(&session).await, after);

    let season = s.season1().await;
    let added = s.queued(&session, json!({ "works": [season], "at": "last" })).await;
    assert_eq!(works(&added["next"]), [e1, e3, e5]);
    for of in [season, s.show] {
        for _ in 0..4 {
            s.clock.advance(Duration::from_secs(2));
            let all = catalog::Access::everything();
            let shuffled = s.playback.queue_shuffled(SAM.profile, &[of], all).await.unwrap();
            assert!(shuffled.contains(&e1) && !shuffled.contains(&e2), "{shuffled:?}");
        }
    }
}

/// Which of its files plays is known only once it does.
#[tokio::test]
async fn what_a_file_holds_goes_by_the_copy_that_plays() {
    let s = server_with(&[FIRST, SECOND]).await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let list = s.playlist("Mine", &[e3, e1, e2, e5]).await;
    let session = s.plays(e3, from("playlist", list, 0)).await;
    assert_eq!(s.source(&session).await, [e1, e2, e5]);
    let added = s.queued(&session, json!({ "works": [list], "at": "last" })).await;
    assert_eq!(works(&added["next"]), [e3, e1, e2, e5]);
    s.cleared(&session).await;
    for (double, after) in [(false, vec![e2, e5]), (true, vec![e5])] {
        let copy = s.copy_of(e1, double).await;
        let mut body = from("playlist", list, 1);
        body["copy"] = json!(copy);
        let session = s.plays(e1, body).await;
        assert_eq!(s.source(&session).await, after, "{double}");
        // From Up next, its other half right after it goes with it.
        s.cleared(&session).await;
        let added = s.queued(&session, json!({ "works": [list], "at": "last" })).await;
        let entry = added["next"][1]["id"].clone();
        let session = s.plays(e1, json!({ "entry": entry, "replaces": session, "copy": copy })).await;
        assert_eq!(s.up_next(&session).await, [vec![e3], after].concat(), "{double}");
        s.cleared(&session).await;
    }
}

/// Played from Up next, from any place there, the file isn't played again by
/// what's first there, or by the list behind it.
#[tokio::test]
async fn a_file_played_from_up_next_isnt_played_again_after_it() {
    let s = server().await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let list = s.playlist("Mine", &[e3, e1, e2, e5]).await;
    let session = s.plays(e3, from("playlist", list, 0)).await;
    let added = s.queued(&session, json!({ "works": [e2], "at": "next" })).await;
    let entry = added["next"][0]["id"].clone();
    let session = s.plays(e2, json!({ "entry": entry, "replaces": session })).await;
    assert_eq!(s.source(&session).await, [e5]);

    let session = s.plays(e5, json!({})).await;
    let mut added = json!(null);
    for work in [e1, e2, e3] {
        added = s.queued(&session, json!({ "works": [work], "at": "last" })).await;
    }
    assert_eq!(works(&added["next"]), [e1, e2, e3], "each as it was asked for");
    let entry = added["next"][1]["id"].clone();
    let session = s.plays(e2, json!({ "entry": entry, "replaces": session })).await;
    assert_eq!(s.up_next(&session).await, [e3]);

    // Several sent to play together, the rest once the first does.
    let changer = playback::Changer::Own { device: "Sam's phone".into() };
    let session = s.plays(e1, json!({})).await.parse().unwrap();
    s.playback.queue_after(session, &changer, &[e2, e5, e2], false).await.unwrap();
    assert_eq!(s.up_next(&session.to_string()).await, [e5, e2, e3], "only the one right after it");
    s.playback.queue_after(session, &changer, &[e5, e2, e3], true).await.unwrap();
    assert_eq!(s.up_next(&session.to_string()).await, [e5, e3]);
}

#[tokio::test]
async fn a_shuffled_list_plays_a_file_once_wherever_its_episodes_come() {
    let s = server().await;
    let [e1, e2, e3, e5] = s.first_season().await;
    // After the title that plays, as the web client sends them.
    let session = s.plays(e2, json!({})).await;
    let added = s.queued(&session, json!({ "works": [e3, e1, e5], "at": "then" })).await;
    assert_eq!(works(&added["next"]), [e3, e5]);
    let session = s.plays(e3, json!({})).await;
    let added = s.queued(&session, json!({ "works": [e2, e5, e1, e5], "at": "then" })).await;
    assert_eq!(works(&added["next"]), [e2, e5, e5], "a title there twice stays");
    // Which file plays isn't known until it does.
    let s = server_with(&[FIRST, SECOND]).await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let session = s.plays(e3, json!({})).await;
    let added = s.queued(&session, json!({ "works": [e1, e5, e2], "at": "then" })).await;
    assert_eq!(works(&added["next"]), [e1, e5, e2]);
    let copy = s.copy_of(e1, true).await;
    let body = json!({ "entry": added["next"][0]["id"], "replaces": session, "copy": copy });
    let session = s.plays(e1, body).await;
    assert_eq!(s.up_next(&session).await, [e5]);
}

/// Shuffled in Up next, nobody chose where they are; one moved since, or put back by Undo, somebody did.
#[tokio::test]
async fn up_next_shuffled_plays_a_file_once_unless_someone_moved_the_other() {
    let s = server_with(&[FIRST, SECOND]).await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let copy = s.copy_of(e1, true).await;
    let changer = playback::Changer::Own { device: "Sam's phone".into() };
    for (moved, put_back) in [(false, false), (true, false), (false, true)] {
        let session = s.plays(e3, json!({})).await;
        for work in [e1, e3, e5, e2, e5, e3] {
            s.queued(&session, json!({ "works": [work], "at": "last" })).await;
        }
        let id = session.parse().unwrap();
        // Until the two are apart, the first of them first.
        let next = loop {
            s.clock.advance(Duration::from_secs(1));
            let next = s.playback.queue_shuffle(id, &changer).await.unwrap().next;
            let at = |work| next.iter().position(|e| e.work == work).unwrap();
            if at(e1) + 1 < at(e2) && at(e2) + 1 < next.len() {
                break next;
            }
        };
        let entry = |work| next.iter().find(|e| e.work == work).unwrap().id;
        if moved {
            s.playback.queue_move(id, &changer, entry(e2), Some(next.last().unwrap().id)).await.unwrap();
        }
        if put_back {
            let taken = playback::TakenOut { from_list: [0].into(), version: None };
            let at = next.iter().position(|e| e.work == e2).unwrap();
            let place = playback::Place { after: Some(next[at - 1].id), before: Some(next[at + 1].id) };
            s.playback.queue_remove(id, &changer, entry(e2)).await.unwrap();
            let back = s.playback.queue_put_back(id, &changer, &[e2], playback::At::Back(place), &taken).await.unwrap();
            assert_eq!(back.next.iter().position(|e| e.work == e2), Some(at));
        }
        s.clock.advance(Duration::from_secs(2));
        let session = s.plays(e1, json!({ "entry": entry(e1), "replaces": session, "copy": copy })).await;
        assert_eq!(s.up_next(&session).await.contains(&e2), moved || put_back);
        s.cleared(&session).await;
    }
}

/// What's put in or moved while the file plays, and the list behind it.
#[tokio::test]
async fn up_next_changed_while_a_file_plays_goes_by_what_was_done() {
    let s = server_with(&[FIRST]).await;
    let [e1, e2, e3, e5] = s.first_season().await;
    let (own, double) = (s.copy_of(e1, false).await, s.copy_of(e1, true).await);
    let changer = playback::Changer::Own { device: "Sam's phone".into() };
    let apart = s.playlist("Apart", &[e1, e3, e2]).await;
    let mut body = from("playlist", apart, 0);
    body["copy"] = json!(double);
    let session = s.plays(e1, body).await;
    let id = session.parse().unwrap();
    for work in [e3, e2, e5] {
        s.queued(&session, json!({ "works": [work], "at": "last" })).await;
    }
    assert_eq!(s.up_next(&session).await, [e3, e2, e5], "apart, as it was asked for");
    s.playback.queue_shuffle(id, &changer).await.unwrap();
    let left = s.up_next(&session).await;
    assert!(left.len() == 2 && !left.contains(&e2), "{left:?}");

    // Sent to play again with the other after it, as several titles are.
    s.clock.advance(Duration::from_secs(2));
    s.cleared(&session).await;
    let _undo = s.playback.queue_to_follow(id, &changer, &[e2, e5]).await.unwrap();
    let session = s.plays(e1, json!({ "replaces": session, "copy": double })).await;
    assert_eq!(s.up_next(&session).await, [e5]);
    // What's passed over in Up next isn't what the list has further down.
    assert_eq!(s.source(&session).await, [e3, e2]);

    // Moved to the end while the first plays from its own file, it stays there.
    s.clock.advance(Duration::from_secs(2));
    s.cleared(&session).await;
    let mut added = json!(null);
    for work in [e3, e1, e2, e5] {
        added = s.queued(&session, json!({ "works": [work], "at": "last" })).await;
    }
    let id = |at: usize| added["next"][at]["id"].clone();
    let session = s.plays(e1, json!({ "entry": id(1), "replaces": session, "copy": own })).await;
    let entry = |at: usize| id(at).as_str().unwrap().parse().unwrap();
    s.playback.queue_move(session.parse().unwrap(), &changer, entry(2), Some(entry(3))).await.unwrap();
    let session = s.plays(e1, json!({ "replaces": session, "copy": double })).await;
    assert_eq!(s.up_next(&session).await, [e3, e5, e2]);
}

/// Passing over the second marks nothing: the file does, played to its end.
#[tokio::test]
async fn an_episode_passed_over_is_watched_once_its_file_is() {
    let s = server().await;
    let [e1, e2, e3, _] = s.first_season().await;
    let list = s.playlist("Both", &[e1, e2, e3]).await;
    let watched = async || {
        let data = s.catalog.people_data(SAM.profile, &[e1, e2]).await.unwrap();
        [e1, e2].map(|id| data.get(&id).is_some_and(|d| d.watched))
    };
    for (position, both) in [(120_000, false), (LENGTH - 5_000, true)] {
        let session = s.plays(e1, from("playlist", list, 0)).await;
        s.clock.advance(Duration::from_secs(60));
        s.report(&session, position).await;
        let next = s.queue(&session).await["source"]["next"][0].clone();
        assert_eq!(next["work"], e3.to_string());
        s.plays(e3, json!({ "entry": next["id"], "replaces": session })).await;
        assert_eq!(watched().await, [both; 2], "at {position}");
    }
}
