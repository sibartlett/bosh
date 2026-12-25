//! Where a title a queue comes to starts (playback.md#asking-to-play): as
//! Play on its show's page would where its place is an old rewatch's, passed
//! by; one left in this viewing, or the first time through, is resumed.

use super::*;

/// Asks for an episode from its start, the show going on after it.
fn from_show(s: &Server) -> Value {
    json!({ "from": { "kind": "show", "id": s.show }, "start_ms": 0 })
}

/// The queue's `entry`, played in place of `session`.
fn entry(entry: &Value, session: &str) -> Value {
    json!({ "entry": entry["id"], "replaces": session })
}

async fn session(s: &Server, work: Uuid, more: Value) -> String {
    s.play(work, more).await["session"].as_str().unwrap().to_owned()
}

impl Server {
    /// Sam saw S1E1 and S1E3, and stopped S1E3 part way through again at
    /// 200 s: the first and the third.
    async fn seen_again(&self) -> [Uuid; 2] {
        let [first, third] = [self.episode(1, 1).await, self.episode(1, 3).await];
        self.watched(SAM.profile, first).await;
        self.watched(SAM.profile, third).await;
        self.played(SAM.profile, third, 200_000).await;
        [first, third]
    }

    /// `works` put next in the session's queue: the queue.
    async fn add_next(&self, session: &str, works: &[Uuid]) -> Value {
        let uri = format!("/api/v1/playback/{session}/queue");
        json(self.send("sam", Method::POST, &uri, Some(json!({ "works": works, "at": "next" }))).await).await
    }
}

#[tokio::test]
async fn a_queue_begins_an_episode_its_shows_page_would_begin() {
    let s = server().await;
    let [first, third] = s.seen_again().await;
    // The first seen again since: the show goes on from it, and its Play begins the third.
    s.watched(SAM.profile, first).await;
    let next = s.show_page("sam").await["next"].clone();
    assert_eq!((next["id"].clone(), next.get("resume")), (json!(third), None), "{next}");

    // Going on by itself, from the show.
    let playing = session(&s, first, from_show(&s)).await;
    let near = s.report(&playing, LENGTH - 20_000).await;
    let mut body = entry(&near["next"]["entry"], &playing);
    body["autoplayed"] = json!(true);
    assert_eq!(s.play(third, body).await["start_ms"], 0);

    // Next, or a jump, to it in the source.
    let playing = session(&s, first, from_show(&s)).await;
    let source = s.queue(&playing).await["source"]["next"][0].clone();
    assert_eq!(works(&json!([source])), [third]);
    assert_eq!(s.play(third, entry(&source, &playing)).await["start_ms"], 0);

    // The same from Up next, during something else.
    let other = s.episode(0, 1).await;
    let playing = session(&s, other, json!({})).await;
    let next = s.add_next(&playing, &[third]).await["next"][0].clone();
    assert_eq!(s.play(third, entry(&next, &playing)).await["start_ms"], 0);

    // Chosen itself, its row still offers its place, as asking for a place does.
    assert_eq!(s.play(third, json!({})).await["start_ms"], 200_000);
    let playing = session(&s, other, json!({})).await;
    let next = s.add_next(&playing, &[third]).await["next"][0].clone();
    let mut body = entry(&next, &playing);
    body["start_ms"] = json!(150_000);
    assert_eq!(s.play(third, body).await["start_ms"], 150_000);
}

/// The episode before reached its end since its place was last written: it
/// counts as finished by the time the next is asked for.
#[tokio::test]
async fn an_episode_only_now_finished_makes_the_nexts_place_an_old_one() {
    let s = server().await;
    let [first, third] = s.seen_again().await;
    let playing = session(&s, first, from_show(&s)).await;
    let near = s.report(&playing, LENGTH - 20_000).await;
    assert_eq!(s.play(third, entry(&near["next"]["entry"], &playing)).await["start_ms"], 0);

    // The same where it stopped just before, and where its entry was given
    // another id since.
    let s = server().await;
    let [first, third] = s.seen_again().await;
    let playing = session(&s, first, from_show(&s)).await;
    let near = s.report(&playing, LENGTH - 20_000).await;
    let mut body = entry(&near["next"]["entry"], &playing);
    let uri = format!("/api/v1/playback/{playing}/report");
    let stopped = json!({ "position_ms": LENGTH - 1_000, "state": "stopped" });
    assert_eq!(s.send("sam", Method::POST, &uri, Some(stopped)).await.status(), StatusCode::OK);
    body["entry"] = json!(Uuid::from_u128(99));
    assert_eq!(s.play(third, body).await["start_ms"], 0);

    // Left before its end, it isn't: the third's place is this viewing's still.
    let s = server().await;
    let [first, third] = s.seen_again().await;
    let playing = session(&s, first, from_show(&s)).await;
    s.report(&playing, 100_000).await;
    let next = s.queue(&playing).await["source"]["next"][0].clone();
    assert_eq!(s.play(third, entry(&next, &playing)).await["start_ms"], 200_000);
}

/// The page loaded again asks as it first did, the entry named: what it
/// plays goes on, though another episode was finished elsewhere meanwhile.
#[tokio::test]
async fn an_entry_asked_for_again_goes_on_from_where_it_got_to() {
    let s = server().await;
    let [first, third] = s.seen_again().await;
    s.watched(SAM.profile, first).await;
    let playing = session(&s, first, from_show(&s)).await;
    let next = s.queue(&playing).await["source"]["next"][0].clone();
    let ask = entry(&next, &playing);
    let mut again = s.play(third, ask.clone()).await;
    assert_eq!(again["start_ms"], 0);
    // Before it has a place of its own, it doesn't go back to the old one.
    for _ in 0..2 {
        again = s.play(third, ask.clone()).await;
        assert_eq!(again["start_ms"], 0);
    }
    s.report(again["session"].as_str().unwrap(), 300_000).await;
    s.playback.tick().await;
    s.watched(SAM.profile, s.episode(1, 5).await).await;
    for _ in 0..2 {
        assert_eq!(s.play(third, ask.clone()).await["start_ms"], 300_000);
    }
}

#[tokio::test]
async fn a_queue_resumes_an_episode_left_part_way_the_first_time() {
    let s = server().await;
    let [first, third] = [s.episode(1, 1).await, s.episode(1, 3).await];
    s.played(SAM.profile, third, 200_000).await;
    let playing = session(&s, first, from_show(&s)).await;
    let near = s.report(&playing, LENGTH - 20_000).await;
    assert_eq!(works(&json!([near["next"]["entry"]])), [third]);
    assert_eq!(s.play(third, entry(&near["next"]["entry"], &playing)).await["start_ms"], 200_000);
}

/// Play on the show's page, its card and its menu's Play go where a queue
/// does: the place left the first time, though another was finished since.
#[tokio::test]
async fn a_shows_play_resumes_an_episode_left_part_way_the_first_time() {
    let s = server().await;
    let [first, third, fifth] = [s.episode(1, 1).await, s.episode(1, 3).await, s.episode(1, 5).await];
    s.played(SAM.profile, third, 200_000).await;
    s.watched(SAM.profile, first).await;
    let next = s.show_page("sam").await["next"].clone();
    assert_eq!((next["id"].clone(), next["why"].clone()), (json!(third), json!("resume")), "{next}");
    assert_eq!(next["resume"]["position_ms"], 200_000);
    let cards = s.continuing("sam").await;
    assert_eq!(cards.len(), 1);
    assert_eq!((cards[0]["id"].clone(), cards[0]["episode"]["next"].clone()), (json!(third), json!(false)));
    assert_eq!(cards[0]["resume"]["position_ms"], 200_000);
    assert_eq!(s.play(third, json!({})).await["start_ms"], 200_000);

    // The one it goes on to has no place: it begins.
    s.watched(SAM.profile, third).await;
    let next = s.show_page("sam").await["next"].clone();
    assert_eq!((next["id"].clone(), next["why"].clone()), (json!(fifth), json!("next")), "{next}");
    assert_eq!(next.get("resume"), None);
}

/// A title's page says whether a queue would begin it though it has a
/// place, for a client that plays it from a download instead.
#[tokio::test]
async fn a_titles_page_says_whether_it_begins_in_turn() {
    let s = server().await;
    let [first, third] = s.seen_again().await;
    let page = async || s.get("sam", &format!("/api/v1/works/{third}")).await;
    // The last thing played: resumed.
    assert_eq!(page().await["begins_in_turn"], false);
    s.watched(SAM.profile, first).await;
    let old = page().await;
    assert_eq!((old["begins_in_turn"].clone(), old["resume"]["position_ms"].clone()), (json!(true), json!(200_000)));
}

/// A show in a list begins its episode as the show's page does.
#[tokio::test]
async fn a_list_begins_its_shows_episode_as_the_shows_page_does() {
    let s = server().await;
    let [first, third] = s.seen_again().await;
    let special = s.episode(0, 1).await;
    let playlist = s.playlist("Mine", &[special, s.show]).await;
    let from = json!({ "from": { "kind": "playlist", "id": playlist, "at": 0 } });

    // The rewatch the last thing played: the show's page resumes it, and so does the list.
    let playing = session(&s, special, from.clone()).await;
    let next = s.queue(&playing).await["source"]["next"][0].clone();
    assert_eq!(works(&json!([next])), [third]);
    assert_eq!(s.show_page("sam").await["next"]["resume"]["position_ms"], 200_000);
    assert_eq!(s.play(third, entry(&next, &playing)).await["start_ms"], 200_000);

    // The first seen again since.
    s.watched(SAM.profile, first).await;
    let playing = session(&s, special, from).await;
    let next = s.queue(&playing).await["source"]["next"][0].clone();
    assert_eq!(works(&json!([next])), [third]);
    assert_eq!(s.play(third, entry(&next, &playing)).await["start_ms"], 0);
}
