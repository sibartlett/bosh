//! Apps' searches of Live TV by name: capitals beyond ASCII match, as the
//! search is written in lower case. And what the guide says of a program
//! (shown live) is kept.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use axum::Router;
use axum::extract::State;
use axum::routing::get;
use context::Context;
use live::{AppChannelQuery, Live, NameBounds, ProgramChannels, ProgramQuery, Seeing};
use uuid::Uuid;

use crate::common::{Home, connect, serve};

/// The guide: a programme on each channel, from an hour on, as a refresh
/// keeps only what's near.
fn guide_text() -> String {
    let at = |hours: i64| {
        let now = jiff::Timestamp::try_from(Context::system().clock().now()).unwrap();
        let time = now + jiff::SignedDuration::from_hours(hours);
        time.strftime("%Y%m%d%H%M%S +0000").to_string()
    };
    let (one, two, three) = (at(1), at(2), at(3));
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<tv>
<channel id="ecole.fr"><display-name>ÉCOLE TV</display-name></channel>
<channel id="other.fr"><display-name>Other</display-name></channel>
<programme start="{one}" stop="{two}" channel="ecole.fr"><title>ÉTÉ À PARIS</title></programme>
<programme start="{two}" stop="{three}" channel="other.fr"><title>Winter</title><live/></programme>
</tv>"#
    )
}

#[derive(Clone)]
struct Served {
    base: String,
    guide: String,
}

async fn playlist(State(served): State<Served>) -> String {
    let base = served.base;
    format!(
        "#EXTM3U url-tvg=\"{base}/guide.xml\"\n\
         #EXTINF:-1 tvg-id=\"ecole.fr\" group-title=\"France\",ÉCOLE TV\n{base}/s/ecole.ts\n\
         #EXTINF:-1 tvg-id=\"other.fr\" group-title=\"France\",Other\n{base}/s/other.ts\n"
    )
}

async fn guide(State(served): State<Served>) -> ([(&'static str, &'static str); 1], String) {
    ([("content-type", "application/xml")], served.guide)
}

#[tokio::test]
async fn names_with_capitals_beyond_ascii_are_found_in_lower_case() {
    let base = serve(|base| {
        Router::new()
            .route("/list.m3u", get(playlist))
            .route("/guide.xml", get(guide))
            .with_state(Served { base: base.to_owned(), guide: guide_text() })
    })
    .await;
    let home = Home::new(Context::system(), vec![Arc::new(live_m3u::M3u), Arc::new(live_xmltv::Xmltv)]).await;
    let live = Live::new(Context::system(), home.db.clone(), home.connections.clone());
    let provider = connect(&live, "m3u", "IPTV", &format!("{base}/list.m3u")).await;
    live.adopt().await.unwrap();
    live.refresh(provider).await.unwrap();
    for guide in live.guides().await.unwrap() {
        live.refresh_guide(guide.id).await.unwrap();
    }
    let seeing = Seeing { profile: Uuid::from_u128(1), groups: None };

    let channels = |search: &str| AppChannelQuery { limit: 50, search: Some(search.to_owned()), ..Default::default() };
    let found = live.app_channels(&seeing, &channels("école")).await.unwrap();
    let names: Vec<&str> = found.items.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["ÉCOLE TV"]);
    assert_eq!(found.total, 1);

    let all = live.app_channels(&seeing, &AppChannelQuery { limit: 50, ..Default::default() }).await.unwrap();
    let ids: Vec<Uuid> = all.items.iter().map(|c| c.id).collect();
    assert_eq!(ids.len(), 2);
    let programs = |search: &str| ProgramQuery {
        channels: ProgramChannels::Named(ids.clone()),
        limit: 50,
        search: Some(search.to_owned()),
        ..ProgramQuery::default()
    };
    let found = live.app_programs(&seeing, &programs("été à")).await.unwrap();
    let titles: Vec<&str> = found.items.iter().map(|p| p.title.as_str()).collect();
    assert_eq!(titles, ["ÉTÉ À PARIS"]);
    assert_eq!(found.total, 1);
    assert!(live.app_programs(&seeing, &programs("hiver")).await.unwrap().items.is_empty());

    let now = jiff::Timestamp::try_from(Context::system().clock().now()).unwrap().as_millisecond();
    let page = live.guide_for(&seeing, &live::Filter::default(), None, 50, now, now + 4 * 3_600_000).await.unwrap();
    let said: Vec<(&str, bool)> =
        page.rows.iter().flat_map(|r| r.programs.iter().map(|p| (p.title.as_str(), p.live))).collect();
    assert_eq!(said.len(), 2);
    assert!(said.contains(&("Winter", true)) && said.contains(&("ÉTÉ À PARIS", false)), "{said:?}");

    // The query's sort name is `catalog::sort_title`'s: from it, and before
    // what follows it, is only that.
    for title in
        ["The Great Escape", "A Question of Sport", "An Idiot Abroad", " The  News ", "The", "A ", "Theory", "The The"]
    {
        let sql = "UPDATE live_programs SET search_title = ?1 WHERE title = 'Winter'";
        let mut tx = home.db.write().await.unwrap();
        sqlx::query(sql).bind(catalog::alike(title)).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let sort = catalog::sort_title(title);
        let names = NameBounds { before: Some(format!("{sort}\u{1}")), from: Some(sort), ..NameBounds::default() };
        let query = ProgramQuery { names, search: None, ..programs("") };
        let found = live.app_programs(&seeing, &query).await.unwrap();
        assert_eq!(found.items.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(), ["Winter"], "{title}");
    }
}
