//! A guide's refresh: one cut off before its end (a download that broke
//! off) is refused, and the programs read before stay.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use context::Context;
use live::Live;
use uuid::Uuid;

use crate::common::{Home, connect, serve};

/// The moment a test's guides are timed from: taken once, so guides built
/// a second apart still line up.
fn base() -> jiff::Timestamp {
    jiff::Timestamp::try_from(Context::system().clock().now()).unwrap()
}

/// A guide time `minutes` after `base`.
fn at(base: jiff::Timestamp, minutes: i64) -> String {
    (base + jiff::SignedDuration::from_mins(minutes)).strftime("%Y%m%d%H%M%S +0000").to_string()
}

fn programme(base: jiff::Timestamp, channel: &str, from: i64, to: i64, title: &str) -> String {
    format!(
        r#"<programme start="{}" stop="{}" channel="{channel}"><title>{title}</title></programme>"#,
        at(base, from),
        at(base, to)
    )
}

fn guide_of(programmes: &str) -> String {
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
<channel id="first.uk"><display-name>First</display-name></channel>
<channel id="second.uk"><display-name>Second</display-name></channel>
{programmes}
</tv>"#
    )
}

#[derive(Clone)]
struct Served {
    base: String,
    guide: Arc<Mutex<String>>,
}

async fn playlist(State(served): State<Served>) -> String {
    let base = served.base;
    format!(
        "#EXTM3U url-tvg=\"{base}/guide.xml\"\n\
         #EXTINF:-1 tvg-id=\"first.uk\" group-title=\"UK\",First\n{base}/s/first.ts\n\
         #EXTINF:-1 tvg-id=\"second.uk\" group-title=\"UK\",Second\n{base}/s/second.ts\n"
    )
}

async fn guide(State(served): State<Served>) -> ([(&'static str, &'static str); 1], String) {
    ([("content-type", "application/xml")], served.guide.lock().unwrap().clone())
}

struct Setup {
    live: Live,
    db: db::Db,
    served: Arc<Mutex<String>>,
    guide: Uuid,
    _home: Home,
}

impl Setup {
    /// A playlist whose guide is `first`, read once.
    async fn new(first: String) -> Self {
        let served = Arc::new(Mutex::new(first));
        let base = serve(|base| {
            Router::new()
                .route("/list.m3u", get(playlist))
                .route("/guide.xml", get(guide))
                .with_state(Served { base: base.to_owned(), guide: served.clone() })
        })
        .await;
        let home = Home::new(Context::system(), vec![Arc::new(live_m3u::M3u), Arc::new(live_xmltv::Xmltv)]).await;
        let live = Live::new(Context::system(), home.db.clone(), home.connections.clone());
        let provider = connect(&live, "m3u", "IPTV", &format!("{base}/list.m3u")).await;
        live.adopt().await.unwrap();
        live.refresh(provider).await.unwrap();
        let guides = live.guides().await.unwrap();
        assert_eq!(guides.len(), 1);
        let guide = guides[0].id;
        live.refresh_guide(guide).await.unwrap();
        Self { live, db: home.db.clone(), served, guide, _home: home }
    }

    fn serve(&self, guide: String) {
        *self.served.lock().unwrap() = guide;
    }

    async fn titles(&self) -> Vec<String> {
        sqlx::query_scalar::<_, String>("SELECT title FROM live_programs ORDER BY title")
            .fetch_all(self.db.read())
            .await
            .unwrap()
    }

    /// The guide the lineup's channel `name` takes its programs from.
    async fn guide_of(&self, name: &str) -> Option<Uuid> {
        sqlx::query_scalar::<_, Option<Uuid>>("SELECT guide FROM live_channels WHERE name = ?1")
            .bind(name)
            .fetch_one(self.db.read())
            .await
            .unwrap()
    }

    /// Whether a channel that's shown has a program to come from the guide.
    async fn coming_up(&self) -> bool {
        self.live.guides().await.unwrap()[0].coming_up
    }

    async fn error(&self) -> Option<String> {
        self.live.guides().await.unwrap()[0].refresh_error.clone()
    }
}

#[tokio::test]
async fn a_guide_cut_off_before_its_end_keeps_the_programs_it_had() {
    let base = base();
    let whole = guide_of(
        &[programme(base, "first.uk", 60, 120, "Morning"), programme(base, "second.uk", 60, 120, "Evening")].concat(),
    );
    let setup = Setup::new(whole.clone()).await;
    assert_eq!(setup.titles().await, ["Evening", "Morning"]);

    // Cut after the first channel's programme: read as whole, the second's
    // would go.
    let at = whole.find("</programme>").unwrap() + "</programme>".len();
    setup.serve(whole[..at].to_owned());
    assert!(setup.live.refresh_guide(setup.guide).await.is_err(), "a guide cut off is refused");
    assert_eq!(setup.titles().await, ["Evening", "Morning"], "the programs it had stay");
    assert_eq!(setup.error().await.as_deref(), Some("live.guide_cut_off"), "the reason shows");
    assert!(setup.coming_up().await, "a rule can be made from those it kept");
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query("UPDATE live_channels SET shown = 0").execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    assert!(!setup.coming_up().await, "not from a hidden channel's");

    // Whole again, it's read as before.
    setup.serve(whole);
    setup.live.refresh_guide(setup.guide).await.unwrap();
    assert_eq!(setup.titles().await, ["Evening", "Morning"]);
    assert_eq!(setup.error().await, None);
}

/// The run of a guide's or a lineup's job that couldn't read it keeps why, as
/// the key its page words, and nothing of where it was read from.
#[tokio::test]
async fn a_run_that_could_not_read_a_guide_or_a_lineup_keeps_why() {
    let setup = Setup::new(guide_of("")).await;
    let provider = setup.live.providers().await.unwrap()[0].id;
    setup.serve("<tv><channel id=\"first.uk\">".into());
    let jobs = jobs::Jobs::builder(Context::system(), setup.db.clone());
    let jobs = setup.live.handlers().into_iter().fold(jobs, |jobs, handler| jobs.handler(handler)).build();
    let running = tokio::spawn({
        let jobs = jobs.clone();
        async move { jobs.run().await.unwrap() }
    });
    let run = async |kind: &str, id: Uuid| {
        jobs.queue(kind, &id.to_string(), jobs::Class::Live, false).await.unwrap();
        let filter = jobs::RunFilter { kind: Some(kind.into()), ..Default::default() };
        for _ in 0..1_000 {
            if let Some(run) = jobs.runs(&filter, 1).await.unwrap().pop() {
                return run;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
        panic!("{kind} never ran");
    };
    let guide = run("live.guide", setup.guide).await;
    assert_eq!((guide.outcome, guide.failed), (jobs::Outcome::Finished, 1), "{guide:?}");
    assert_eq!(guide.summary.as_deref(), Some("The guide couldn't be read"));
    assert_eq!(guide.error.as_deref(), Some("live.guide_cut_off"));

    // One nothing answers for: its address stays out of the run.
    setup.live.connections().close(provider).await;
    let lineup = run("live.refresh", provider).await;
    assert_eq!((lineup.outcome, lineup.failed), (jobs::Outcome::Finished, 1), "{lineup:?}");
    assert_eq!(lineup.error.as_deref(), Some("live.not_open"));
    running.abort();
}

#[tokio::test]
async fn a_guide_cut_off_after_programs_were_written_leaves_none_overlapping() {
    let base = base();
    let first = guide_of(
        &[
            programme(base, "first.uk", 60, 180, "Old"),
            programme(base, "first.uk", 310, 315, "Gap"),
            programme(base, "second.uk", 6000, 6060, "Later"),
        ]
        .concat(),
    );
    let setup = Setup::new(first).await;
    // One long over, as a guide that's always cut off would leave.
    let past = base.as_millisecond() - 8 * 3_600_000;
    let mut tx = setup.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO live_programs (guide, channel, start, stop, title) VALUES (?1, 'first.uk', ?2, ?3, 'Past')",
    )
    .bind(setup.guide)
    .bind(past)
    .bind(past + 3_600_000)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(setup.titles().await, ["Gap", "Later", "Old", "Past"]);

    // More than a write's worth (2,000) before the cut: the first channel's
    // five-minute programmes from an hour on, then the second's.
    let programmes: String = ["first.uk", "second.uk"]
        .iter()
        // The first's 50th left out: a gap.
        .flat_map(|c| {
            (0..1_100)
                .filter(move |i| (*c, *i) != ("first.uk", 50))
                .map(move |i| programme(base, c, 60 + 5 * i, 65 + 5 * i, &format!("{c} {i}")))
        })
        .collect();
    let cut = guide_of(&programmes);
    let at = cut.find("second.uk 1000").unwrap();
    setup.serve(cut[..at].to_owned());
    assert!(setup.live.refresh_guide(setup.guide).await.is_err());
    let titles = setup.titles().await;
    assert!(titles.contains(&"Later".to_owned()), "what nothing new overlaps stays");
    assert!(titles.contains(&"Gap".to_owned()), "between new programs, too");
    assert!(!titles.contains(&"Old".to_owned()), "what the programs written overlap goes");
    assert!(!titles.contains(&"Past".to_owned()), "what's long over goes");
    assert!(titles.contains(&"first.uk 0".to_owned()), "a write's worth was kept");
    assert!(titles.contains(&"second.uk 999".to_owned()), "and what was read after it");
}

#[tokio::test]
async fn a_guide_cut_off_after_its_channels_changed_matches_the_lineup_to_them() {
    let base = base();
    // The second channel isn't in the guide yet: its feed has no guide.
    let first = format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
<channel id="first.uk"><display-name>First</display-name></channel>
{}
</tv>"#,
        programme(base, "first.uk", 60, 120, "Morning")
    );
    let setup = Setup::new(first).await;
    assert_eq!(setup.guide_of("Second").await, None);

    // It's listed now, with a programme, but the guide's cut off after it.
    let whole = guide_of(
        &[programme(base, "second.uk", 60, 120, "Evening"), programme(base, "first.uk", 60, 120, "Morning")].concat(),
    );
    let at = whole.find("</programme>").unwrap() + "</programme>".len();
    setup.serve(whole[..at].to_owned());
    assert!(setup.live.refresh_guide(setup.guide).await.is_err());
    assert_eq!(setup.guide_of("Second").await, Some(setup.guide), "its channel takes the guide it's in now");
}
