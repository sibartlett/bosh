//! Recovery on real sockets. Break one SQLite read at a time in the
//! disposable database. Keep writes, token checks and keep-alives working.

use super::*;
use tokio::sync::watch;
use tracing_subscriber::prelude::*;

const CHECK: Duration = Duration::from_millis(50);

// A barrier for failures that produce no frame. The single-thread runtime
// keeps the subscriber local to this test, even under cargo test.
#[derive(Clone)]
struct Failures(watch::Sender<(usize, usize)>);

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for Failures {
    fn on_event(&self, event: &tracing::Event<'_>, _: tracing_subscriber::layer::Context<'_, S>) {
        let metadata = event.metadata();
        if metadata.target() == "jellyfin::socket" && metadata.fields().field("changes").is_some() {
            match *metadata.level() {
                tracing::Level::WARN => self.0.send_modify(|counts| counts.0 += 1),
                tracing::Level::DEBUG => self.0.send_modify(|counts| counts.1 += 1),
                _ => {}
            }
        }
    }
}

impl Failures {
    fn listen() -> (Self, tracing::subscriber::DefaultGuard) {
        let failures = Self(watch::Sender::new((0, 0)));
        let logs = tracing::subscriber::set_default(tracing_subscriber::registry().with(failures.clone()));
        (failures, logs)
    }

    async fn wait(&self, warnings: usize, retries: usize) {
        let mut counts = self.0.subscribe();
        let ready = counts.wait_for(|(w, r)| w + r >= warnings + retries);
        let _ = tokio::time::timeout(Duration::from_secs(5), ready).await;
        assert_eq!(*counts.borrow(), (warnings, retries));
    }
}

fn only_library(id: Uuid) -> limits::Limits {
    limits::Limits { libraries: Some(vec![id]), ..limits::Limits::default() }
}

async fn connected(s: &Server, token: &str) -> Socket {
    let mut socket = app_socket(s, token).await;
    assert_eq!(next(&mut socket).await["MessageType"], "ForceKeepAlive");
    socket
}

async fn get(s: &Server, token: &str, uri: &str) -> Value {
    let answer = s.send(Method::GET, uri, None, &[("x-emby-token", token)]).await;
    assert_eq!(answer.status(), StatusCode::OK, "{uri}");
    json(answer).await
}

async fn library(socket: &mut Socket, id: Uuid) {
    let changed = next(socket).await;
    let id = id.simple().to_string();
    assert_eq!(changed["MessageType"], "LibraryChanged", "{changed}");
    assert_eq!(changed["Data"]["CollectionFolders"], json!([id]));
    assert_eq!(changed["Data"]["ItemsUpdated"], json!([id]));
    assert_eq!(changed["Data"]["ItemsAdded"], json!([]));
}

async fn collection(s: &Server, works: Vec<Uuid>) -> Uuid {
    s.catalog
        .add_collection(catalog::NewCollection {
            library: s.library,
            title: "Heists".into(),
            summary: None,
            rule: None,
            works,
            builtin: None,
            kept_by: None,
        })
        .await
        .unwrap()
        .id
}

#[tokio::test]
async fn the_forwarder_recovers_the_library_that_fell_out_of_the_hub() {
    let s = server().await;
    let other = s.second_library().await;
    let (sam, _) = s.sign_in(MOONFIN, "sam").await;
    let (alex, profile) = s.sign_in(SWIFTFIN, "alex").await;
    s.limits.set(Uuid::parse_str(&profile).unwrap(), only_library(other)).await.unwrap();
    let mut sams = connected(&s, &sam).await;
    let mut alexs = connected(&s, &alex).await;
    let changes = s.hub.library_changes();
    let id = collection(&s, vec![s.work]).await;
    s.hub.publish(api::Event::library_changed(s.library));
    for _ in 0..256 {
        s.hub.publish(api::Event::library_changed(other));
    }
    assert_eq!(changes.len(), 257);
    tokio::spawn(s.jellyfin.clone().tell_library_changes(changes));
    library(&mut sams, s.library).await;
    let page = get(&s, &sam, &format!("/Items?ParentId={id}")).await;
    assert_eq!(page["Items"][0]["Id"], s.id(), "{page}");
    assert_eq!(get(&s, &alex, "/Items?IncludeItemTypes=Movie&Recursive=true").await["TotalRecordCount"], 0);
    // A subsequent visible change fences both sockets' earlier frames.
    s.jellyfin.library_changed(other);
    library(&mut sams, other).await;
    library(&mut alexs, other).await;
}

#[tokio::test]
async fn the_collection_write_publishes_even_if_the_next_lookup_fails() {
    let s = server().await;
    let id = collection(&s, vec![]).await;
    let (token, _) = s.sign_in(MOONFIN, "sam").await;
    let mut socket = connected(&s, &token).await;
    let mut published = s.hub.library_changes();
    tokio::spawn(s.jellyfin.clone().tell_library_changes(s.hub.library_changes()));
    // The membership commits, but reading the collection as a whole
    // now fails to decode its summary.
    run(
        &s.db,
        "CREATE TRIGGER unreadable AFTER INSERT ON collection_works BEGIN
        UPDATE collections SET summary = CAST(x'FF' AS TEXT) WHERE id = NEW.collection_id; END",
    )
    .await;
    let answer = s
        .send(
            Method::POST,
            &format!("/api/v1/collections/{id}/works"),
            Some(json!({"works":[s.work]})),
            &[("cookie", &s.sam), ("x-requested-with", "web")],
        )
        .await;
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(json(answer).await["added"], 1);
    assert!(s.catalog.collection(id).await.is_err());
    assert_eq!(published.try_recv().unwrap(), s.library);
    library(&mut socket, s.library).await;
    run(&s.db, "UPDATE collections SET summary = NULL").await;
    let page = get(&s, &token, &format!("/Items?ParentId={id}")).await;
    assert_eq!(page["Items"][0]["Id"], s.id(), "{page}");
}

#[tokio::test]
async fn the_scan_is_still_owed_without_a_counted_change() {
    let s = server_checking_every(CHECK).await;
    let other = s.second_library().await;
    let (sam, _) = s.sign_in(MOONFIN, "sam").await;
    let (alex, user) = s.sign_in(SWIFTFIN, "alex").await;
    let mut sams = connected(&s, &sam).await;
    let mut alexs = connected(&s, &alex).await;
    let (failures, _logs) = Failures::listen();
    let before = s.catalog.change_number().await.unwrap();
    run(&s.db, "ALTER TABLE libraries RENAME COLUMN name TO unavailable").await;
    s.jellyfin.library_changed(s.library);
    failures.wait(2, 0).await;
    s.limits.set(Uuid::parse_str(&user).unwrap(), only_library(other)).await.unwrap();
    for _ in 0..10 {
        s.jellyfin.library_changed(s.library);
        s.jellyfin.library_may_have_changed(other);
    }
    assert!(until_keep_alive(&mut sams).await.is_empty());
    run(&s.db, "ALTER TABLE libraries RENAME COLUMN unavailable TO name").await;
    assert_eq!(s.catalog.change_number().await.unwrap(), before);
    s.clock.advance(CHECK);
    library(&mut sams, s.library).await;
    s.jellyfin.library_changed(other);
    library(&mut sams, other).await;
    library(&mut alexs, other).await;
    failures.wait(2, 0).await;
    for (token, sees) in [(&sam, true), (&alex, false)] {
        let views = get(&s, token, "/UserViews").await;
        assert_eq!(views["Items"].as_array().unwrap().iter().any(|v| v["Id"] == s.library.simple().to_string()), sees);
    }
}

async fn break_data(s: &Server) {
    run(&s.db, "ALTER TABLE work_states RENAME COLUMN item_rating TO unavailable").await;
}

async fn restore_data(s: &Server) {
    run(&s.db, "ALTER TABLE work_states RENAME COLUMN unavailable TO item_rating").await;
}

async fn watched(s: &Server, socket: &mut Socket, token: &str, user: &str, played: bool) {
    let frame = next(socket).await;
    assert_eq!(frame["MessageType"], "UserDataChanged", "{frame}");
    assert_eq!(frame["Data"]["UserId"], user);
    let list = frame["Data"]["UserDataList"].as_array().unwrap();
    assert_eq!(list.len(), 1);
    assert_eq!(list[0]["ItemId"], s.id());
    assert_eq!(list[0]["Played"], played);
    let read = get(s, token, &format!("/UserItems/{}/UserData", s.id())).await;
    assert_eq!(read["Played"], played, "{read}");
}

#[tokio::test]
async fn a_change_queued_while_the_socket_opens_can_still_be_retried() {
    let s = server_checking_every(CHECK).await;
    let (token, user) = s.sign_in(MOONFIN, "sam").await;
    let profile = Uuid::parse_str(&user).unwrap();
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Watched).await.unwrap();
    let seq = s.catalog.profile_change_number(profile).await.unwrap();
    let mut socket = connected(&s, &token).await;
    let (failures, _logs) = Failures::listen();
    // As if the mark committed between subscribing and reading the
    // opening counter. Its notification is read after both.
    break_data(&s).await;
    s.catalog.send_people_change(catalog::PeopleChange::one(profile, s.work, seq, vec![catalog::DataField::Watched]));
    failures.wait(1, 0).await;
    restore_data(&s).await;
    s.clock.advance(CHECK);
    watched(&s, &mut socket, &token, &user, true).await;
    assert!(until_keep_alive(&mut socket).await.is_empty());
}

#[tokio::test]
async fn a_socket_that_missed_its_opening_counter_and_first_notification_reads_current_state() {
    let s = server_checking_every(CHECK).await;
    let (token, user) = s.sign_in(MOONFIN, "sam").await;
    let profile = Uuid::parse_str(&user).unwrap();
    run(&s.db, "ALTER TABLE profile_seq RENAME COLUMN value TO unavailable").await;
    let mut socket = connected(&s, &token).await;
    run(&s.db, "ALTER TABLE profile_seq RENAME COLUMN unavailable TO value").await;
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Watched).await.unwrap();
    // Overrun the shared channel before the socket can read the mark.
    for seq in 0..1100 {
        s.catalog.send_people_change(catalog::PeopleChange::one(
            Uuid::nil(),
            s.work,
            seq,
            vec![catalog::DataField::Watched],
        ));
    }
    watched(&s, &mut socket, &token, &user, true).await;
    assert!(until_keep_alive(&mut socket).await.is_empty());
}

#[tokio::test]
async fn repeated_failures_back_off_and_both_apps_get_only_the_latest_mark() {
    let s = server_checking_every(CHECK).await;
    let (sam, user) = s.sign_in(MOONFIN, "sam").await;
    let (second, _) = s.sign_in(SWIFTFIN, "sam").await;
    let (alex, _) = s.sign_in(MOONFIN, "alex").await;
    let mut first = connected(&s, &sam).await;
    let mut other = connected(&s, &second).await;
    let mut theirs = connected(&s, &alex).await;
    let (failures, _logs) = Failures::listen();
    let profile = Uuid::parse_str(&user).unwrap();
    break_data(&s).await;
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Watched).await.unwrap();
    failures.wait(2, 0).await;
    // First the list of missed changes fails, then the counter itself,
    // then reading the latest state of the listed title fails repeatedly.
    run(&s.db, "ALTER TABLE progress RENAME COLUMN seq TO unavailable").await;
    s.clock.advance(CHECK);
    failures.wait(2, 2).await;
    run(&s.db, "ALTER TABLE progress RENAME COLUMN unavailable TO seq").await;
    run(&s.db, "ALTER TABLE profile_seq RENAME COLUMN value TO unavailable").await;
    s.clock.advance(CHECK * 2);
    failures.wait(2, 4).await;
    run(&s.db, "ALTER TABLE profile_seq RENAME COLUMN unavailable TO value").await;
    for (n, delay) in [4, 8, 8].into_iter().enumerate() {
        s.clock.advance(CHECK * delay);
        failures.wait(2, 6 + 2 * n).await;
    }
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Unwatched).await.unwrap();
    for seq in 0..1100 {
        s.catalog.send_people_change(catalog::PeopleChange::one(
            profile,
            s.work,
            seq,
            vec![catalog::DataField::Watched],
        ));
    }
    s.clock.advance(CHECK * 7);
    tokio::time::sleep(CHECK * 2).await;
    failures.wait(2, 10).await;
    restore_data(&s).await;
    s.clock.advance(CHECK);
    watched(&s, &mut first, &sam, &user, false).await;
    watched(&s, &mut other, &second, &user, false).await;
    for socket in [&mut first, &mut other, &mut theirs] {
        assert!(until_keep_alive(socket).await.is_empty());
    }
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Watched).await.unwrap();
    watched(&s, &mut first, &sam, &user, true).await;
    watched(&s, &mut other, &second, &user, true).await;
    assert!(until_keep_alive(&mut theirs).await.is_empty());
}

#[tokio::test]
async fn a_retry_checks_what_each_profile_can_still_watch() {
    let s = server_checking_every(CHECK).await;
    let (sam, user) = s.sign_in(MOONFIN, "sam").await;
    let (alex, member) = s.sign_in(SWIFTFIN, "alex").await;
    let mut sams = connected(&s, &sam).await;
    let mut alexs = connected(&s, &alex).await;
    let (failures, _logs) = Failures::listen();
    break_data(&s).await;
    for who in [&user, &member] {
        s.catalog.mark_watched(Uuid::parse_str(who).unwrap(), s.work, catalog::Mark::Watched).await.unwrap();
    }
    failures.wait(2, 0).await;
    // The library stays visible, but the movie is unrated.
    let limits = limits::Limits { age: Some(limits::AgeLimit::Age { age: 12 }), ..limits::Limits::default() };
    s.limits.set(Uuid::parse_str(&member).unwrap(), limits).await.unwrap();
    restore_data(&s).await;
    s.clock.advance(CHECK);
    watched(&s, &mut sams, &sam, &user, true).await;
    let uri = format!("/UserItems/{}/UserData", s.id());
    assert_eq!(s.app(SWIFTFIN, &alex, Method::GET, &uri, None).await.status(), StatusCode::NOT_FOUND);
    s.jellyfin.library_changed(s.library);
    library(&mut alexs, s.library).await;
    assert!(until_keep_alive(&mut alexs).await.is_empty());
    failures.wait(2, 0).await;
}

#[tokio::test]
async fn closing_signing_out_and_replacing_a_token_discard_pending_work() {
    let s = server_checking_every(CHECK).await;
    let (sam, user) = s.sign_in(MOONFIN, "sam").await;
    let password = s.app_password().await;
    let old = s.sign_in_with(SWIFTFIN, &password).await;
    let mut closed = connected(&s, &sam).await;
    let mut signed_out = connected(&s, &sam).await;
    let mut replaced = connected(&s, &old).await;
    let (failures, _logs) = Failures::listen();
    let profile = Uuid::parse_str(&user).unwrap();
    break_data(&s).await;
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Watched).await.unwrap();
    failures.wait(3, 0).await;
    closed.close(None).await.unwrap();
    assert!(next(&mut closed).await.get("closed").is_some());
    let mut reopened = connected(&s, &sam).await;
    let new = s.sign_in_with(SWIFTFIN, &password).await;
    assert_ne!(new, old);
    assert_eq!(next(&mut replaced).await["closed"], jellyfin::CLOSE_SIGNED_OUT);
    let mut fresh = connected(&s, &new).await;
    // Only the remaining original socket still owes a retry.
    s.clock.advance(CHECK);
    failures.wait(3, 1).await;
    assert_eq!(s.app(MOONFIN, &sam, Method::POST, "/Sessions/Logout", None).await.status(), StatusCode::NO_CONTENT);
    for socket in [&mut signed_out, &mut reopened] {
        assert_eq!(next(socket).await["closed"], jellyfin::CLOSE_SIGNED_OUT);
    }
    restore_data(&s).await;
    s.clock.advance(CHECK * 2);
    let uri = format!("/UserItems/{}/UserData", s.id());
    assert_eq!(get(&s, &new, &uri).await["Played"], true);
    for token in [&sam, &old] {
        assert_eq!(s.app(MOONFIN, token, Method::GET, &uri, None).await.status(), StatusCode::UNAUTHORIZED);
    }
    assert!(until_keep_alive(&mut fresh).await.is_empty());
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Unwatched).await.unwrap();
    watched(&s, &mut fresh, &new, &user, false).await;
    failures.wait(3, 1).await;
}

#[tokio::test]
async fn unreadable_limits_never_authorize_a_refresh_from_cached_access() {
    let s = server_checking_every(CHECK).await;
    let other = s.second_library().await;
    let (token, user) = s.sign_in(MOONFIN, "alex").await;
    let profile = Uuid::parse_str(&user).unwrap();
    let mut socket = connected(&s, &token).await;
    let (failures, _logs) = Failures::listen();
    run(&s.db, "ALTER TABLE profile_limits RENAME COLUMN limits TO unavailable").await;
    s.jellyfin.library_changed(s.library);
    s.catalog.mark_watched(profile, s.work, catalog::Mark::Watched).await.unwrap();
    failures.wait(2, 0).await;
    assert!(until_keep_alive(&mut socket).await.is_empty());
    // Restore the limits and narrow them in one commit. Only the second
    // library's refresh can now reach this socket.
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("ALTER TABLE profile_limits RENAME COLUMN unavailable TO limits").execute(&mut *tx).await.unwrap();
    let limits = only_library(other);
    s.limits.set_profile_limits(&mut tx, profile, limits).await.unwrap();
    tx.commit().await.unwrap();
    s.jellyfin.library_changed(other);
    s.clock.advance(CHECK);
    library(&mut socket, other).await;
    assert!(until_keep_alive(&mut socket).await.is_empty());
    assert_eq!(get(&s, &token, "/Items?IncludeItemTypes=Movie&Recursive=true").await["TotalRecordCount"], 0);
}
