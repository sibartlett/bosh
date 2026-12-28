//! Profile guide pages and jumps to a channel number.

#![allow(clippy::unwrap_used)]

use std::sync::Arc;

use context::{Context, ManualClock, SeededRandom};
use live::{Filter, Live, Seeing};
use uuid::Uuid;

use crate::common::Home;

const HOUR: i64 = 3_600_000;
const EVEN: Uuid = Uuid::from_u128(2);

fn context() -> Context {
    Context::new(Arc::new(ManualClock::at_unix_secs(864_000)), Arc::new(SeededRandom::new(7)))
}

fn viewer() -> Seeing {
    Seeing { profile: Uuid::nil(), groups: None }
}

async fn lineup(db: &db::Db, channels: u32, slots: u32) {
    let mut tx = db.write().await.unwrap();
    sqlx::raw_sql(
        "INSERT INTO accounts(id, name, created) VALUES (zeroblob(16), 'Home', 0);
         INSERT INTO profiles(id, account_id, name, role, main, created)
         VALUES (zeroblob(16), zeroblob(16), 'Viewer', 3, 1, 0);
         INSERT INTO connections(id, integration, name, roles, config, created, updated)
         VALUES (zeroblob(16), 'xmltv', 'Guide', '[]', '{}', 0, 0);
         INSERT INTO live_guides(connection_id, position) VALUES (zeroblob(16), 0);
         INSERT INTO live_groups(id, name) VALUES (unhex(printf('%032x', 1)), 'Odd'), (unhex(printf('%032x', 2)), 'Even');",
    )
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "WITH RECURSIVE numbers(n) AS (VALUES(1) UNION ALL SELECT n+1 FROM numbers WHERE n < ?1)
         INSERT INTO live_channels(id, name, search_name, number, group_id, guide, guide_channel, shown, rank, created)
         SELECT unhex(printf('%032x', n)), 'TV ' || n, 'tv ' || n, n, unhex(printf('%032x', 2 - n%2)),
                zeroblob(16), n, 1, n, 0 FROM numbers",
    )
    .bind(channels)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        r#"WITH RECURSIVE slots(i) AS (VALUES(0) UNION ALL SELECT i+1 FROM slots WHERE i+1 < ?1)
           INSERT INTO live_programs(guide, channel, start, stop, title, description, categories, episode)
           SELECT guide, guide_channel, i*1800000, (i+1)*1800000, name || ' show ' || i,
                  'The latest from around the world.', '["News"]', i FROM live_channels CROSS JOIN slots"#,
    )
    .bind(slots)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    db.gather_statistics().await.unwrap();
}

async fn setup(channels: u32, slots: u32, changes: &'static str) -> (Home, Live) {
    let context = context();
    let home = Home::new(context.clone(), vec![]).await;
    lineup(&home.db, channels, slots).await;
    let mut tx = home.db.write().await.unwrap();
    sqlx::raw_sql(changes).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let live = Live::new(context, home.db.clone(), home.connections.clone());
    (home, live)
}

#[tokio::test]
async fn a_guide_page_keeps_shared_and_empty_rows_and_caps_each_channel() {
    let (_home, live) = setup(
        14,
        505,
        "UPDATE live_channels SET shown = 0 WHERE rank = 2;
         UPDATE live_channels SET guide_channel = '4' WHERE rank = 8;
         UPDATE live_channels SET guide_channel = NULL WHERE rank = 6;
         UPDATE live_channels SET rank = 15 - rank;
         UPDATE live_programs SET start = start / 1800000, stop = stop / 1800000;
         UPDATE live_programs SET work_id = x'00' WHERE channel = '12' AND start = 502;
         UPDATE live_programs SET stop = 4 WHERE channel = '4' AND start = 1;",
    )
    .await;
    let seeing = Seeing { groups: Some(vec![EVEN]), ..viewer() };
    let all = Filter::default();
    // The bad work id is just beyond the cap. Moving one slot later brings it into the answer.
    assert!(matches!(
        live.guide_for(&seeing, &all, Some("1"), 4, 3, 505).await,
        Err(live::LiveError::Db(sqlx::Error::ColumnDecode { .. }))
    ));
    let page = live.guide_for(&seeing, &all, Some("1"), 4, 2, 505).await.unwrap();
    assert_eq!((page.total, page.next.as_deref()), (6, Some("5")));
    assert_eq!(page.rows.len(), 4);
    for (row, id) in page.rows.iter().zip([12, 10, 8, 6]) {
        assert_eq!(row.channel.id, Uuid::from_u128(id));
        if id == 6 {
            assert!(row.programs.is_empty());
            continue;
        }
        assert_eq!(row.programs.len(), 500);
        let first = if id == 8 { 1 } else { 2 };
        for (p, i) in row.programs.iter().zip(first..) {
            assert_eq!(p.start, i);
            assert_eq!(p.title, format!("TV {} show {i}", if id == 8 { 4 } else { id }));
        }
    }
    for (id, cursor, total, count) in [(8, None, 1, 1), (8, Some("1"), 1, 0), (1, None, 0, 0), (2, None, 0, 0)] {
        let single = Filter { channel: Some(Uuid::from_u128(id)), ..all.clone() };
        let page = live.guide_for(&seeing, &single, cursor, 1, 2, 4).await.unwrap();
        assert_eq!((page.total, page.rows.len(), page.next), (total, count, None));
    }
    let page = live.guide_for(&seeing, &all, Some("3"), 100, 2, 4).await.unwrap();
    assert_eq!(page.next, None);
    assert_eq!(page.rows.len(), 3);
    assert!(page.rows[1].programs.is_empty());
    for row in [&page.rows[0], &page.rows[2]] {
        assert_eq!(
            row.programs.iter().map(|p| p.title.as_str()).collect::<Vec<_>>(),
            ["TV 4 show 1", "TV 4 show 2", "TV 4 show 3"]
        );
    }
    assert!(live.guide_for(&seeing, &all, Some("6"), 1, 0, 1).await.unwrap().rows.is_empty());
    assert!(live.guide_for(&seeing, &all, Some("-1"), 1, 0, 1).await.is_err());
    for (from, to) in [(0, 0), (0, 72 * HOUR + 1), (i64::MIN, i64::MAX)] {
        assert!(live.guide_for(&seeing, &all, None, 1, from, to).await.is_err());
    }
}

#[tokio::test]
async fn a_jump_finds_the_first_exact_number_in_the_filtered_order() {
    let (_home, live) = setup(
        430,
        1,
        "UPDATE live_channels SET shown = 0 WHERE rank = 2;
         UPDATE live_channels SET number = '07.1' WHERE rank IN (1, 2, 12, 14);
         UPDATE live_channels SET number = NULL WHERE rank = 4;
         INSERT INTO live_favorites SELECT zeroblob(16), id, 0 FROM live_channels WHERE rank % 3 = 0;
         INSERT INTO live_recent SELECT zeroblob(16), id, 864000000 - rank % 7 FROM live_channels WHERE rank <= 20;
         INSERT INTO live_plays SELECT id, 10, rank % 5 + 1 FROM live_channels WHERE rank <= 18;",
    )
    .await;
    let seeing = Seeing { groups: Some(vec![EVEN]), ..viewer() };
    let all = Filter::default();
    assert_eq!(live.place_of(&seeing, &all, "430").await.unwrap(), Some(213));
    assert_eq!(live.place_of(&seeing, &all, " 07.1 ").await.unwrap(), Some(4));
    for number in ["", "7.1", "07", "07.10", "3", "431"] {
        assert_eq!(live.place_of(&seeing, &all, number).await.unwrap(), None);
    }
    for filter in [
        Filter { group: Some(Uuid::from_u128(1)), ..all.clone() },
        Filter { channel: Some(Uuid::from_u128(14)), ..all.clone() },
        Filter { favorites: true, ..all.clone() },
        Filter { recent: true, ..all.clone() },
        Filter { watched_most: true, ..all.clone() },
        Filter { recent: true, watched_most: true, ..all.clone() },
        Filter { q: Some(" TV 1 ".into()), ..all.clone() },
        Filter { q: Some("07.1".into()), ..all.clone() },
    ] {
        let page = live.channels_for(&seeing, &filter, None, 200).await.unwrap();
        assert!(page.next.is_none());
        for number in ["07.1", "6", "10", "18", "20", "30", "102", "430"] {
            let expected = page.items.iter().position(|c| c.number.as_deref() == Some(number));
            assert_eq!(
                live.place_of(&seeing, &filter, number).await.unwrap(),
                expected.map(|i| i as i64),
                "{filter:?} {number}"
            );
        }
    }
}

#[tokio::test]
#[ignore = "manual measurement on a synthetic lineup"]
async fn guide_reads() {
    use std::path::PathBuf;

    use integrations::{Connections, Registry, SecretKey};

    let dir = PathBuf::from(std::env::var_os("BOSH_LIVE_BENCH").unwrap());
    let size: u32 = std::env::var("CHANNELS").unwrap().parse().unwrap();
    let case = std::env::var("CASE").unwrap();
    let path = dir.join(format!("lineup-{size}.db"));
    if case == "seed" {
        std::fs::File::create_new(&path).unwrap();
        let db = db::migrated(&path).await;
        lineup(&db, size, 144).await;
        db.close().await;
        return;
    }
    assert!(path.exists());
    let db = db::Db::open(&path).await.unwrap();
    let context = context();
    let connections = Connections::new(context.clone(), db.clone(), Registry::new(), SecretKey::derive(&[3; 32]), dir);
    let live = Live::new(context, db, connections);
    let mut seeing = viewer();
    let mut filter = Filter::default();
    let (limit, from, to) = match case.as_str() {
        "single" => {
            filter.channel = Some(EVEN);
            (1, 0, 3 * HOUR)
        }
        "page" => (100, 0, 3 * HOUR),
        "wide" => (100, 0, 72 * HOUR),
        "empty" => (100, -HOUR, 0),
        jump => {
            let last = size.to_string();
            let number = match jump {
                "early" => "1",
                "late" => &last,
                "missing" => "0",
                "filtered" => {
                    seeing.groups = Some(vec![EVEN]);
                    filter.q = Some("TV".into());
                    &last
                }
                _ => panic!("unknown case"),
            };
            return measure(size, &case, || live.place_of(&seeing, &filter, number)).await;
        }
    };
    measure(size, &case, || live.guide_for(&seeing, &filter, None, limit, from, to)).await;
}

async fn measure<T: serde::Serialize, F: Future<Output = Result<T, live::LiveError>>>(
    size: u32,
    case: &str,
    read: impl Fn() -> F,
) {
    use sha2::{Digest, Sha256};

    let clock = Context::system();
    let mut samples = Vec::new();
    for i in 0..43 {
        let start = clock.clock().elapsed();
        let answer = read().await.unwrap();
        let elapsed = clock.clock().elapsed() - start;
        if i == 0 {
            let digest = Sha256::digest(serde_json::to_vec(&answer).unwrap());
            println!("answer {size} {case} {digest:02x?}");
        }
        if i >= 3 {
            samples.push(elapsed.as_secs_f64() * 1000.0);
        }
    }
    samples.sort_by(f64::total_cmp);
    println!("ms {size} {case} {:.3} {:.3}", (samples[19] + samples[20]) / 2.0, samples[37]);
}
