//! What a title's copies say of it to a profile: only those in libraries it
//! sees count, in rules, sorts and durations (catalog.md#access).

#![allow(clippy::unwrap_used)]

use std::collections::HashMap;
use std::sync::Arc;

use catalog::{
    Access, Catalog, EpisodesOf, LibraryOrder, LibraryPlace, RuleScope, Search, SmartRule, SortKey, WorksFilter,
    WorksQuery, WorksSort,
};
use context::{Context, ManualClock, SeededRandom};
use serde_json::{Value, json};
use uuid::Uuid;

const PROFILE: Uuid = Uuid::from_u128(4000);
/// Two libraries, each with a folder of the same id plus 10.
const SEEN: Uuid = Uuid::from_u128(1);
const UNSEEN: Uuid = Uuid::from_u128(2);
/// A movie with a copy in each: a plain one, and a longer 4K one, newer,
/// in the other.
const HEAT: Uuid = Uuid::from_u128(100);
/// A movie in the first alone, longer than its Heat.
const RONIN: Uuid = Uuid::from_u128(101);
/// A show whose episode has a copy in each too.
const SHOW: Uuid = Uuid::from_u128(200);
const SEASON: Uuid = Uuid::from_u128(201);
const EPISODE: Uuid = Uuid::from_u128(202);

const MINUTE: i64 = 60_000;
const NONE: [Uuid; 0] = [];

struct Fixture {
    _dir: tempfile::TempDir,
    db: db::Db,
    catalog: Catalog,
}

fn folder(library: Uuid) -> Uuid {
    Uuid::from_u128(library.as_u128() + 10)
}

impl Fixture {
    async fn sql(&self, sql: &'static str) {
        let mut tx = self.db.write().await.unwrap();
        sqlx::raw_sql(sql).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    }

    /// A copy of `work` in `library`, its file as `finest` or plain.
    async fn copy(&self, n: u128, work: Uuid, library: Uuid, minutes: i64, finest: bool) {
        let id = Uuid::from_u128(n);
        let (width, height, range, language, edition) = match finest {
            true => (3840, 2160, "hdr10", "fra", Some("Director's Cut")),
            false => (1920, 1080, "sdr", "eng", None),
        };
        let mut tx = self.db.write().await.unwrap();
        sqlx::query(
            "INSERT INTO files (id, location_id, path, size, change_seq, added, width, height, dynamic_range)
             VALUES (?1, ?2, ?3, 1, 0, ?4, ?5, ?6, ?7)",
        )
        .bind(id)
        .bind(folder(library))
        .bind(format!("{n}.mkv"))
        .bind(i64::try_from(n).unwrap())
        .bind(width)
        .bind(height)
        .bind(range)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO file_tracks (file_id, stream, kind, language) VALUES (?1, 1, 'audio', ?2)")
            .bind(id)
            .bind(language)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO copies (id, work_id, origin, added, seq, duration, edition)
             VALUES (?1, ?2, 'scanned', ?3, 0, ?4, ?5)",
        )
        .bind(id)
        .bind(work)
        .bind(i64::try_from(n).unwrap())
        .bind(minutes * MINUTE)
        .bind(edition)
        .execute(&mut *tx)
        .await
        .unwrap();
        sqlx::query("INSERT INTO copy_parts (copy_id, position, file_id) VALUES (?1, 1, ?1)")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query(
            "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
             SELECT ?1, id, parent_id, root_id, kind, 1, 1, ?3 FROM works WHERE id IN (?2, (SELECT root_id FROM works WHERE id = ?2))",
        )
        .bind(library)
        .bind(work)
        .bind(i64::try_from(n).unwrap())
        .execute(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }

    async fn found(&self, access: &Access, kind: &str, condition: Value) -> Vec<Uuid> {
        self.found_in(access, kind, condition, RuleScope::Everywhere).await
    }

    async fn found_in(&self, access: &Access, kind: &str, condition: Value, scope: RuleScope) -> Vec<Uuid> {
        let rule = json!({ "version": 1, "kind": kind, "match": { "all": [condition] } });
        let rule = SmartRule::parse(&rule).unwrap();
        let found = self.catalog.evaluate_rule(access, PROFILE, &rule, scope, 0, 100).await.unwrap();
        found.items.into_iter().map(|w| w.id).collect()
    }
}

async fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let db = db::migrated(&dir.path().join("bosh.db")).await;
    let clock = Arc::new(ManualClock::at_unix_secs(1_795_000_000));
    let catalog = Catalog::new(Context::new(clock, Arc::new(SeededRandom::new(7))), db.clone());
    let mut tx = db.write().await.unwrap();
    for library in [SEEN, UNSEEN] {
        for sql in [
            "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
             VALUES (?1, 'Library', 'movies', 1, 'en', 'US', 0, 0)",
            "INSERT INTO locations (id, library_id, connection_id, root, position) VALUES (?2, ?1, ?2, '/', 1)",
        ] {
            sqlx::query(sql).bind(library).bind(folder(library)).execute(&mut *tx).await.unwrap();
        }
    }
    for (id, title) in [(HEAT, "Heat"), (RONIN, "Ronin")] {
        sqlx::query(
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', ?2, ?2, 'provider', 0)",
        )
        .bind(id)
        .bind(title)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    for (id, kind, parent) in [(SHOW, "show", None), (SEASON, "season", Some(SHOW)), (EPISODE, "episode", Some(SEASON))]
    {
        sqlx::query(
            "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", origin, seq)
             VALUES (?1, ?2, ?3, ?4, 'en', 'Severance', 'severance', 1, 'provider', 0)",
        )
        .bind(id)
        .bind(kind)
        .bind(parent)
        .bind(SHOW)
        .execute(&mut *tx)
        .await
        .unwrap();
    }
    tx.commit().await.unwrap();
    let f = Fixture { _dir: dir, db, catalog };
    f.copy(300, HEAT, SEEN, 100, false).await;
    f.copy(301, HEAT, UNSEEN, 170, true).await;
    f.copy(302, RONIN, SEEN, 120, false).await;
    f.copy(303, EPISODE, SEEN, 40, false).await;
    f.copy(304, EPISODE, UNSEEN, 55, true).await;
    f
}

fn limited() -> Access {
    Access::new(Some(vec![SEEN]), Vec::new())
}

#[tokio::test]
async fn a_rule_reads_only_the_copies_a_profile_sees() {
    let f = fixture().await;
    let conditions = [
        json!({ "field": "resolution", "op": "is", "values": ["4k"] }),
        json!({ "field": "hdr", "op": "is", "values": [true] }),
        json!({ "field": "audio_language", "op": "is", "values": ["fra"] }),
        json!({ "field": "edition", "op": "contains", "values": ["director"] }),
        json!({ "field": "duration", "op": "at_least", "values": [150] }),
    ];
    for condition in conditions {
        assert_eq!(f.found(&Access::everything(), "movie", condition.clone()).await, [HEAT], "{condition}");
        assert!(f.found(&limited(), "movie", condition.clone()).await.is_empty(), "{condition}");
    }
    // A show by its episodes' copies.
    for finest in [
        json!({ "field": "resolution", "op": "is", "values": ["4k"] }),
        json!({ "field": "edition", "op": "contains", "values": ["director"] }),
    ] {
        assert_eq!(f.found(&Access::everything(), "show", finest.clone()).await, [SHOW], "{finest}");
        assert!(f.found(&limited(), "show", finest.clone()).await.is_empty(), "{finest}");
    }
    let without = json!({ "field": "edition", "op": "not_contains", "values": ["director"] });
    assert!(f.found(&Access::everything(), "show", without.clone()).await.is_empty());
    assert_eq!(f.found(&limited(), "show", without).await, [SHOW]);
    // What its own copies say is found still, and negated.
    let plain = json!({ "field": "resolution", "op": "is", "values": ["1080p"] });
    assert_eq!(f.found(&limited(), "movie", plain).await, [HEAT, RONIN]);
    let not = json!({ "field": "hdr", "op": "is", "values": [false] });
    assert_eq!(f.found(&limited(), "movie", not).await, [HEAT, RONIN]);
}

/// A library's rule reads the copies in it, not another library's of the
/// same title that the profile sees too; a playlist's reads them all.
#[tokio::test]
async fn a_librarys_rule_reads_only_its_own_copies() {
    let f = fixture().await;
    let all = Access::everything();
    let condition = |field: &str, op: &str, value: Value| json!({ "field": field, "op": op, "values": [value] });
    // What Heat's and the episode's copies in the other library alone are,
    // and what those in this one are.
    for (there, here) in [
        (condition("resolution", "is", json!("4k")), condition("resolution", "is_not", json!("4k"))),
        (condition("hdr", "is", json!(true)), condition("hdr", "is", json!(false))),
        (condition("audio_language", "is", json!("fra")), condition("audio_language", "is_not", json!("fra"))),
        (condition("edition", "contains", json!("director")), condition("edition", "not_contains", json!("director"))),
        (condition("duration", "at_least", json!(150)), condition("duration", "at_most", json!(149))),
    ] {
        let found = async |condition: &Value, scope| f.found_in(&all, "movie", condition.clone(), scope).await;
        assert_eq!(found(&there, RuleScope::Library(SEEN)).await, NONE, "{there}");
        assert_eq!(found(&here, RuleScope::Library(SEEN)).await, [HEAT, RONIN], "{here}");
        assert_eq!(found(&there, RuleScope::Library(UNSEEN)).await, [HEAT], "{there}");
        assert_eq!(found(&here, RuleScope::Library(UNSEEN)).await, NONE, "{here}");
        assert_eq!(found(&there, RuleScope::Everywhere).await, [HEAT], "{there}");
        assert_eq!(found(&here, RuleScope::Everywhere).await, [RONIN], "{here}");
        // A show by its episodes' copies: it has no length.
        if there["field"] != "duration" {
            for (condition, library) in [(&there, UNSEEN), (&here, SEEN)] {
                for looked in [SEEN, UNSEEN] {
                    let found = f.found_in(&all, "show", condition.clone(), RuleScope::Library(looked)).await;
                    assert_eq!(found == [SHOW], looked == library, "{condition} in {looked}");
                }
            }
        }
    }
    // Subtitles, by a file beside the copy in the other library.
    f.sql(
        r#"UPDATE files SET sidecars = '[{"kind":"subtitle","path":"a.srt","language":"fr"}]'
           WHERE id = x'0000000000000000000000000000012d'"#,
    )
    .await;
    let french = condition("subtitle_language", "is", json!("fra"));
    assert_eq!(f.found_in(&all, "movie", french.clone(), RuleScope::Library(SEEN)).await, NONE);
    assert_eq!(f.found_in(&all, "movie", french, RuleScope::Library(UNSEEN)).await, [HEAT]);
}

/// A title with no files here isn't "not 4K": there's nothing to judge. One
/// whose file is gone is the same; a condition about the title itself still
/// finds both.
#[tokio::test]
async fn a_rule_on_what_copies_arent_leaves_out_titles_with_none() {
    let f = fixture().await;
    let nots = [
        json!({ "field": "resolution", "op": "is_not", "values": ["4k"] }),
        json!({ "field": "hdr", "op": "is", "values": [false] }),
        json!({ "field": "audio_language", "op": "is_not", "values": ["fra"] }),
        json!({ "field": "subtitle_language", "op": "is_not", "values": ["fra"] }),
        json!({ "field": "edition", "op": "not_contains", "values": ["director"] }),
    ];
    // Ronin and the show have been asked for, their files not here yet.
    f.sql(
        "UPDATE library_works SET copies = 0, reachable = 0, added = NULL
             WHERE work_id <> x'00000000000000000000000000000064';
         DELETE FROM copies WHERE work_id <> x'00000000000000000000000000000064'",
    )
    .await;
    for not in &nots {
        for scope in [RuleScope::Library(SEEN), RuleScope::Everywhere] {
            assert_eq!(f.found_in(&limited(), "movie", not.clone(), scope).await, [HEAT], "{not}");
            assert_eq!(f.found_in(&limited(), "show", not.clone(), scope).await, NONE, "{not}");
        }
    }
    let titled = json!({ "field": "title", "op": "not_contains", "values": ["zzz"] });
    assert_eq!(f.found(&limited(), "movie", titled.clone()).await, [HEAT, RONIN]);
    f.sql("UPDATE files SET missing_since = 1; UPDATE library_works SET copies = 0, reachable = 0").await;
    for not in &nots {
        assert_eq!(f.found(&limited(), "movie", not.clone()).await, NONE, "{not}");
    }
}

/// However a file tags a language: by any of its codes, and with a region,
/// as Jellyfin's apps' filters find it.
#[tokio::test]
async fn a_rule_on_a_language_finds_every_way_files_tag_it() {
    let f = fixture().await;
    // Ronin's one track in the library seen; Heat's is English.
    let tag = async |kind: &str, tag: &str| {
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("UPDATE file_tracks SET kind = ?2, language = ?3 WHERE file_id = ?1")
            .bind(Uuid::from_u128(302))
            .bind(kind)
            .bind(tag)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    let rule = |field: &str, op: &str, code: &str| json!({ "field": field, "op": op, "values": [code] });
    for (code, tags) in [
        ("por", &["por", "pt", "pt-BR", "pt_BR", "PT-br", "por-BR", "pob"][..]),
        // As the rule editor has it, and as Plex's rules come.
        ("fra", &["fra", "fre", "fr", "fr-CA"]),
        ("fre", &["fra", "fre", "fr", "fr_CA"]),
        // One not known here is itself, with a region too.
        ("tlh", &["tlh", "tlh-Latn"]),
        // A group's code finds each of its languages, in any region.
        ("nor", &["nor", "no", "nob", "nb", "nb-NO", "nno", "nn"]),
        ("zho", &["chi", "zh-Hant", "cmn", "cmn_Hans", "yue"]),
    ] {
        for (field, kind) in [("audio_language", "audio"), ("subtitle_language", "subtitle")] {
            for tagged in tags {
                tag(kind, tagged).await;
                assert_eq!(f.found(&limited(), "movie", rule(field, "is", code)).await, [RONIN], "{code}, {tagged}");
                assert_eq!(f.found(&limited(), "movie", rule(field, "is_not", code)).await, [HEAT], "{code}, {tagged}");
            }
        }
    }
    // Another language, though its tag starts alike, or has it as a region.
    for tagged in ["spa", "ptx", "pt.BR", "es-PT", "br", ""] {
        tag("audio", tagged).await;
        assert!(f.found(&limited(), "movie", rule("audio_language", "is", "por")).await.is_empty(), "{tagged:?}");
    }
    // One of a group's finds itself alone, not another nor the group's.
    for (code, tagged, found) in [
        ("nob", "nb", &[RONIN][..]),
        ("nob", "nor", &[]),
        ("nob", "nno", &[]),
        ("cmn", "cmn-Hans", &[RONIN]),
        ("cmn", "zho", &[]),
        // With the group's code before it, as BCP 47 also writes it.
        ("yue", "zh-yue", &[RONIN]),
        ("yue", "zh-yue-HK", &[RONIN]),
        ("yue", "chi_yue", &[RONIN]),
        ("zho", "zh-yue", &[RONIN]),
        ("cmn", "zh-yue", &[]),
        ("yue", "zh-HK", &[]),
        ("hak", "zh-hakka", &[RONIN]),
        ("nob", "no-nb", &[RONIN]),
        ("nob", "no-nno", &[]),
        // Not what follows another language.
        ("yue", "en-yue", &[]),
    ] {
        tag("audio", tagged).await;
        let rule = rule("audio_language", "is", code);
        assert_eq!(f.found(&limited(), "movie", rule).await, found, "{code}, {tagged}");
    }
    // A show by its episodes'.
    f.sql("UPDATE file_tracks SET language = 'pt-BR' WHERE file_id = x'0000000000000000000000000000012f'").await;
    assert_eq!(f.found(&limited(), "show", rule("audio_language", "is", "por")).await, [SHOW]);
}

/// Subtitle files beside a video count as its own tracks do, as Jellyfin's
/// apps' filters have it.
#[tokio::test]
async fn a_rule_on_a_subtitle_language_finds_the_files_beside_a_video() {
    let f = fixture().await;
    let beside = async |file: u128, language: Value| {
        let sidecars = json!([
            { "kind": "nfo", "path": "a.nfo", "language": "deu" },
            { "kind": "subtitle", "path": "a.srt", "language": language },
        ]);
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("UPDATE files SET sidecars = '[]'").execute(&mut *tx).await.unwrap();
        sqlx::query("UPDATE files SET sidecars = ?2 WHERE id = ?1")
            .bind(Uuid::from_u128(file))
            .bind(sidecars.to_string())
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    let found = async |kind: &str, field: &str, op: &str, code: &str| {
        f.found(&limited(), kind, json!({ "field": field, "op": op, "values": [code] })).await
    };
    let subtitles = "subtitle_language";
    for (language, code) in
        [("fr", "fra"), ("fr-CA", "fre"), ("pt-BR", "por"), ("nb", "nor"), ("tlh", "tlh"), ("zh-yue", "yue")]
    {
        // Ronin's.
        beside(302, json!(language)).await;
        assert_eq!(found("movie", subtitles, "is", code).await, [RONIN], "{language}, {code}");
        assert_eq!(found("movie", subtitles, "is_not", code).await, [HEAT], "{language}, {code}");
        // They're no audio, and what else is beside it is no subtitles.
        assert!(found("movie", "audio_language", "is", code).await.is_empty(), "{language}, {code}");
        assert!(found("movie", subtitles, "is", "deu").await.is_empty());
        // An episode's, and its show's by it.
        beside(303, json!(language)).await;
        assert_eq!(found("episode", subtitles, "is", code).await, [EPISODE], "{language}, {code}");
        assert_eq!(found("show", subtitles, "is", code).await, [SHOW], "{language}, {code}");
        assert!(found("show", subtitles, "is_not", code).await.is_empty(), "{language}, {code}");
    }
    // One whose name gives no language, and one beside a copy that isn't seen.
    beside(302, Value::Null).await;
    assert_eq!(found("movie", subtitles, "is_not", "fra").await, [HEAT, RONIN]);
    beside(301, json!("fr")).await;
    assert!(found("movie", subtitles, "is", "fra").await.is_empty());
    let everything = json!({ "field": subtitles, "op": "is", "values": ["fra"] });
    assert_eq!(f.found(&Access::everything(), "movie", everything).await, [HEAT]);
}

/// Sorting by duration reads a library's own copies, as the condition on it
/// does: its smart collections, and its listing. A playlist's reads them
/// all, or those in the libraries its rule names.
#[tokio::test]
async fn a_librarys_sort_by_duration_reads_only_its_own_copies() {
    let f = fixture().await;
    f.copy(305, RONIN, UNSEEN, 90, false).await;
    let all = Access::everything();
    let sorted = async |conditions: Value, scope| -> Vec<Uuid> {
        let rule = SmartRule::parse(&json!({
            "version": 1, "kind": "movie", "match": { "all": conditions }, "sort": { "by": "duration" },
        }))
        .unwrap();
        let found = f.catalog.evaluate_rule(&all, PROFILE, &rule, scope, 0, 100).await.unwrap();
        found.items.into_iter().map(|w| w.id).collect()
    };
    // Heat is 100 minutes in one and 170 in the other, Ronin 120 and 90.
    assert_eq!(sorted(json!([]), RuleScope::Library(SEEN)).await, [HEAT, RONIN]);
    assert_eq!(sorted(json!([]), RuleScope::Library(UNSEEN)).await, [RONIN, HEAT]);
    assert_eq!(sorted(json!([]), RuleScope::Everywhere).await, [RONIN, HEAT]);
    let named = json!([{ "field": "library", "op": "is", "values": [SEEN.to_string()] }]);
    assert_eq!(sorted(named, RuleScope::Everywhere).await, [HEAT, RONIN]);
    let cpu = jobs::CpuPool::new(1);
    let order = LibraryOrder::named("duration", false, PROFILE).unwrap();
    for (library, expected) in [(SEEN, [HEAT, RONIN]), (UNSEEN, [RONIN, HEAT])] {
        let (filter, page) = (WorksFilter::default(), (LibraryPlace::Start, 10));
        let window = f.catalog.library_window(&cpu, &all, library, &filter, order, page).await.unwrap();
        let films: Vec<_> = window.rows.iter().map(|w| w.id).filter(|id| *id != SHOW).collect();
        assert_eq!(films, expected);
    }
}

/// A rule naming a collection goes by the libraries the profile has, as one
/// naming a library does.
#[tokio::test]
async fn a_rule_naming_a_collection_goes_by_the_profiles_libraries() {
    let f = fixture().await;
    let add = async |library, title: &str, works: Vec<Uuid>| {
        let new = catalog::NewCollection {
            library,
            title: title.into(),
            summary: None,
            rule: None,
            works,
            builtin: None,
            kept_by: None,
        };
        f.catalog.add_collection(new).await.unwrap().id.to_string()
    };
    let here = add(SEEN, "Here", vec![RONIN]).await;
    let there = add(UNSEEN, "There", vec![HEAT]).await;
    let condition = |op: &str, values: &[&String]| json!({ "field": "collection", "op": op, "values": values });
    for (condition, everywhere, limited_to) in [
        (condition("is", &[&here]), &[RONIN][..], &[RONIN][..]),
        (condition("is", &[&there]), &[HEAT], &[]),
        (condition("is", &[&here, &there]), &[HEAT, RONIN], &[RONIN]),
        (condition("is_not", &[&there]), &[RONIN], &[HEAT, RONIN]),
        (condition("is_not", &[&here, &there]), &[], &[HEAT]),
    ] {
        assert_eq!(f.found(&Access::everything(), "movie", condition.clone()).await, everywhere, "{condition}");
        assert_eq!(f.found(&limited(), "movie", condition.clone()).await, limited_to, "{condition}");
    }
}

#[tokio::test]
async fn sorts_and_durations_are_of_the_copies_a_profile_sees() {
    let f = fixture().await;
    let (all, limited) = (Access::everything(), limited());
    let by_length =
        WorksQuery { kinds: vec!["movie".into()], limit: 10, sort: WorksSort::Runtime, ..Default::default() };
    let sorted = async |access: &Access| -> Vec<Uuid> {
        f.catalog.query_works(access, &by_length).await.unwrap().items.into_iter().map(|w| w.id).collect()
    };
    assert_eq!(sorted(&all).await, [RONIN, HEAT]);
    assert_eq!(sorted(&limited).await, [HEAT, RONIN]);
    let cpu = jobs::CpuPool::new(1);
    // A library sorts by its own reading of the same keys.
    let sorts = [
        ("title", WorksSort::Name),
        ("year", WorksSort::Year),
        ("released", WorksSort::Released),
        ("latest_episode", WorksSort::LatestEpisode),
        ("added", WorksSort::Added),
        ("audience_rating", WorksSort::AudienceRating),
        ("critic_rating", WorksSort::CriticRating),
        ("content_rating", WorksSort::RatingAge),
        ("duration", WorksSort::Runtime),
        ("times_watched", WorksSort::TimesWatched),
        ("last_watched", WorksSort::LastPlayed),
    ];
    for (name, sort) in sorts {
        for (access, descending) in [(&all, false), (&all, true), (&limited, false), (&limited, true)] {
            let listing = WorksQuery {
                kinds: vec!["movie".into(), "show".into()],
                libraries: Some(vec![SEEN]),
                profile: Some(PROFILE),
                limit: 10,
                sort,
                descending,
                ..Default::default()
            };
            let listed = f.catalog.query_works(access, &listing).await.unwrap();
            let order = LibraryOrder::named(name, descending, PROFILE).unwrap();
            let (filter, page) = (WorksFilter::default(), (LibraryPlace::Start, 10));
            let window = f.catalog.library_window(&cpu, access, SEEN, &filter, order, page).await.unwrap();
            assert_eq!(
                window.rows.iter().map(|w| w.id).collect::<Vec<_>>(),
                listed.items.iter().map(|w| w.id).collect::<Vec<_>>(),
                "{name}, descending: {descending}"
            );
        }
    }

    for (access, movie, episode) in [(&all, 170, 55), (&limited, 100, 40)] {
        let durations = f.catalog.durations(access, &[HEAT, EPISODE]).await.unwrap();
        assert_eq!((durations[&HEAT], durations[&EPISODE]), (movie * MINUTE, episode * MINUTE));
        let queued = f.catalog.queue_titles(access, &[HEAT, EPISODE]).await.unwrap();
        let lengths: Vec<_> = queued.iter().map(|t| (t.duration, t.has_copy)).collect();
        assert_eq!(lengths, [(Some(movie * MINUTE), true), (Some(episode * MINUTE), true)]);
        let listed = f.catalog.episodes(access, EpisodesOf::Show(SHOW), false, None, None).await.unwrap();
        assert_eq!(listed[0].duration, Some(episode * MINUTE));
        let (_, season) = f.catalog.season_episodes(access, SHOW, 1).await.unwrap().unwrap();
        assert_eq!(season[0].duration, Some(episode * MINUTE));
    }
}

/// How long a list runs (catalog.md#how-long-a-list-runs): of the copies a
/// profile sees where the list looks, the longest of each title.
#[tokio::test]
async fn a_lists_length_is_of_the_copies_a_profile_sees() {
    let f = fixture().await;
    let (all, limited) = (Access::everything(), limited());
    let run_time = async |access: &Access, libraries: Option<Vec<Uuid>>, works: &[Uuid]| {
        f.catalog.run_time(access, libraries, works).await.unwrap()
    };
    assert_eq!(run_time(&all, None, &[HEAT, RONIN]).await, Some(290));
    assert_eq!(run_time(&limited, None, &[HEAT, RONIN]).await, Some(220));
    assert_eq!(run_time(&all, Some(vec![SEEN]), &[HEAT, RONIN]).await, Some(220), "a collection's own library");
    let rule = json!({ "version": 1, "kind": "movie",
        "match": { "all": [{ "field": "library", "op": "is", "values": [SEEN] }] } });
    let rule = SmartRule::parse(&rule).unwrap();
    let named = f.catalog.run_time(&all, RuleScope::Everywhere.libraries(&rule), &[HEAT, RONIN]).await.unwrap();
    assert_eq!(named, Some(220), "the libraries a playlist's rule names");
    assert_eq!(run_time(&all, None, &[HEAT, RONIN, HEAT]).await, Some(460), "one there twice plays twice");

    // An episode counts, and a show doesn't, whatever its metadata expects.
    f.sql("UPDATE works SET runtime = 3000000 WHERE kind = 'show'").await;
    assert_eq!(run_time(&all, None, &[SHOW, EPISODE]).await, Some(55));
    assert_eq!(run_time(&all, None, &[SHOW]).await, None);
    assert_eq!(run_time(&all, None, &[]).await, None);

    // Without a copy's length, what the metadata expects; without either, nothing.
    f.sql("UPDATE copies SET duration = NULL WHERE work_id = x'00000000000000000000000000000065'").await;
    assert_eq!(run_time(&all, None, &[HEAT, RONIN]).await, Some(170));
    f.sql("UPDATE works SET runtime = 7140000 WHERE id = x'00000000000000000000000000000065'").await;
    assert_eq!(run_time(&all, None, &[HEAT, RONIN]).await, Some(170 + 119));
}

/// Two episodes in one file play as one, and are numbered as one where the
/// profile sees the file.
#[tokio::test]
async fn two_episodes_in_one_file_run_once_and_say_both_numbers() {
    let f = fixture().await;
    later_episode(&f, UNSEEN).await;
    f.sql(
        "UPDATE copies SET part_of = x'00000000000000000000000000000130', duration = 3300000
         WHERE work_id = x'000000000000000000000000000000cb'",
    )
    .await;
    let (all, second) = (Access::everything(), Uuid::from_u128(203));
    assert_eq!(f.catalog.run_time(&all, None, &[EPISODE, second]).await.unwrap(), Some(55));
    assert_eq!(f.catalog.run_time(&all, None, &[second]).await.unwrap(), Some(55));

    let also = f.catalog.also_in_row(&all, &[EPISODE, second, HEAT]).await.unwrap();
    assert_eq!(also.into_iter().map(|(id, also)| (id, also[0].number)).collect::<Vec<_>>(), [(EPISODE, 2)]);
    assert_eq!(f.catalog.also_in_row(&limited(), &[EPISODE]).await.unwrap(), HashMap::new());
    let named = async |access: &Access| {
        let queued = f.catalog.queue_titles(access, &[EPISODE]).await.unwrap()[0].also_episodes.clone();
        let place = f.catalog.episode_places(access, &[EPISODE]).await.unwrap().remove(&EPISODE).unwrap();
        (queued, place.also.iter().map(|also| also.number).collect::<Vec<_>>())
    };
    assert_eq!(named(&all).await, (vec![2], vec![2]));
    assert_eq!(named(&limited()).await, (vec![], vec![]));
    assert_eq!(f.catalog.activity_works(&[EPISODE]).await.unwrap()[&EPISODE].also, [2]);

    // In two files as long as each other, both count by the same one.
    f.sql(
        "INSERT INTO copies (id, work_id, origin, added, seq, duration, part_of) VALUES
         (x'000000000000000000000000000001fe', x'000000000000000000000000000000ca', 'scanned', 1, 1, 6600000, NULL),
         (x'000000000000000000000000000001f0', x'000000000000000000000000000000ca', 'scanned', 1, 1, 6600000, NULL),
         (x'000000000000000000000000000001f1', x'000000000000000000000000000000cb', 'scanned', 1, 1, 6600000, x'000000000000000000000000000001f0'),
         (x'000000000000000000000000000001fd', x'000000000000000000000000000000cb', 'scanned', 1, 1, 6600000, x'000000000000000000000000000001fe')",
    )
    .await;
    assert_eq!(f.catalog.run_time(&all, None, &[EPISODE, second]).await.unwrap(), Some(110));

    // With a file of its own too, the second is listed apart.
    f.sql(
        "INSERT INTO copies (id, work_id, origin, added, seq)
         VALUES (x'000000000000000000000000000002ff', x'000000000000000000000000000000cb', 'scanned', 1, 1)",
    )
    .await;
    assert_eq!(f.catalog.also_in_row(&all, &[EPISODE]).await.unwrap(), HashMap::new());
}

#[tokio::test]
async fn a_queued_title_has_no_copy_once_its_files_are_hidden() {
    let f = fixture().await;
    f.sql("UPDATE files SET missing_since = 1 WHERE location_id = x'0000000000000000000000000000000b'").await;
    let has = async |access: &Access| f.catalog.queue_titles(access, &[HEAT]).await.unwrap()[0].has_copy;
    assert!(has(&Access::everything()).await, "the other library's");
    assert!(!has(&limited()).await);
}

#[tokio::test]
async fn a_copy_that_skips_a_disc_is_neither_missing_nor_offline() {
    let f = fixture().await;
    let limited = limited();
    let unavailable = async || f.catalog.unavailable_copies(&limited, &[HEAT]).await.unwrap()[&HEAT];
    // Its discs 1 and 3, both there.
    f.sql(
        "INSERT INTO files (id, location_id, path, size, change_seq, added)
         VALUES (x'00000000000000000000000000000999', x'0000000000000000000000000000000b', 'cd3.mkv', 1, 0, 0);
         INSERT INTO copy_parts (copy_id, position, file_id)
         VALUES (x'0000000000000000000000000000012c', 3, x'00000000000000000000000000000999')",
    )
    .await;
    assert_eq!(unavailable().await, (0, 0));
    f.sql("UPDATE locations SET reachable = 0").await;
    assert_eq!(unavailable().await, (0, 0), "its folder offline: the disc it skips still won't be there");
    let whole = f.catalog.unavailable_copies(&limited, &[RONIN]).await.unwrap()[&RONIN];
    assert_eq!(whole, (0, 1), "one that plays once its folder is back");
    f.sql("UPDATE locations SET holding = 1; UPDATE files SET missing_since = 1 WHERE path = 'cd3.mkv'").await;
    assert_eq!(unavailable().await, (1, 0), "a disc missing");
}

/// A search by an episode of a double file: the file's first answers for both,
/// as near as either name is, in the libraries searched.
#[tokio::test]
async fn a_double_files_first_is_found_and_ranked_by_its_seconds_name() {
    let f = fixture().await;
    // The show's second episode, in the one file with its first.
    later_episode(&f, UNSEEN).await;
    let second = Uuid::from_u128(203);
    f.sql(
        "UPDATE works SET title = 'Glasgow', sort_title = 'glasgow' WHERE id = x'000000000000000000000000000000cb';
         UPDATE works SET title = 'Glasgow Block', sort_title = 'glasgow block'
         WHERE id = x'000000000000000000000000000000ca';
         UPDATE copies SET part_of = x'00000000000000000000000000000130'
         WHERE work_id = x'000000000000000000000000000000cb'",
    )
    .await;
    let found = async |access: &Access, term: &str, library: Option<Uuid>| -> Vec<(Uuid, SortKey)> {
        let query = WorksQuery {
            kinds: vec!["episode".into()],
            libraries: library.map(|id| vec![id]),
            search: Some(term.into()),
            sort: WorksSort::Nearest,
            limit: 10,
            ..WorksQuery::default()
        };
        let page = f.catalog.query_works(access, &query).await.unwrap();
        assert_eq!(page.total, i64::try_from(page.items.len()).unwrap());
        page.items.into_iter().map(|w| (w.id, w.key)).collect()
    };
    let (whole, begun) = (vec![(EPISODE, SortKey::Int(1))], vec![(EPISODE, SortKey::Int(3))]);
    let all = Access::everything();
    let both = Access::new(Some(vec![SEEN, UNSEEN]), Vec::new());
    for access in [&all, &both] {
        assert_eq!(found(access, "glasgow", None).await, whole);
        assert_eq!(found(access, "glasgow", Some(UNSEEN)).await, whole);
        assert_eq!(found(access, "glasgow", Some(SEEN)).await, begun);
    }
    assert_eq!(found(&limited(), "glasgow", None).await, begun);
    f.sql("UPDATE works SET title = 'Hello', sort_title = 'hello' WHERE id = x'000000000000000000000000000000cb'")
        .await;
    assert_eq!(found(&all, "hello", None).await.len(), 1);
    assert_eq!(found(&all, "hello", Some(SEEN)).await, []);
    assert_eq!(found(&limited(), "hello", None).await, []);
    // Bosh's own search lists the row the second is in too.
    let search = Search::new(f.catalog.clone(), jobs::CpuPool::new(1));
    search.build().await.unwrap();
    let ids = async |access: &Access| -> Vec<Uuid> {
        search.works("hello", PROFILE, access, 10).await.unwrap().into_iter().map(|w| w.id).collect()
    };
    assert_eq!(ids(&all).await, [EPISODE]);
    assert_eq!(ids(&limited()).await, NONE);
    // The show's page joins them by a file in a library seen, as its lists do.
    for (access, first) in [(&all, Some(EPISODE)), (&both, Some(EPISODE)), (&limited(), None)] {
        let (_, season) = f.catalog.season_episodes(access, SHOW, 1).await.unwrap().unwrap();
        assert_eq!(season.iter().map(|e| (e.id, e.follows)).collect::<Vec<_>>(), [(EPISODE, None), (second, first)]);
    }
}

/// A second episode, of a later day, with a 4K copy in `library`.
async fn later_episode(f: &Fixture, library: Uuid) {
    f.sql(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", date, origin, seq)
         SELECT x'000000000000000000000000000000cb', kind, parent_id, root_id, language, 'Later', 'later', 2,
                '2026-06-01', origin, seq FROM works WHERE id = x'000000000000000000000000000000ca';
         UPDATE works SET date = '2022-02-18' WHERE id = x'000000000000000000000000000000ca';
         DELETE FROM library_works WHERE work_id = x'000000000000000000000000000000c8'",
    )
    .await;
    f.copy(305, Uuid::from_u128(203), library, 50, true).await;
    f.sql(
        "INSERT OR IGNORE INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
         SELECT library_id, root_id, root_id, 'show', 1, 1, added FROM library_works WHERE kind = 'episode'",
    )
    .await;
}

#[tokio::test]
async fn a_shows_episodes_in_an_unseen_library_dont_give_it_their_release_dates() {
    let f = fixture().await;
    later_episode(&f, UNSEEN).await;
    let recent = json!({ "field": "episode_released", "op": "after", "values": ["2026-01-01"] });
    assert_eq!(f.found(&Access::everything(), "show", recent.clone()).await, [SHOW]);
    assert!(f.found(&limited(), "show", recent).await.is_empty());
}

/// A show has an episode released lately once it's out, today's too, and
/// not while it's still to come.
#[tokio::test]
async fn a_shows_episode_is_released_lately_once_its_out() {
    let f = fixture().await;
    later_episode(&f, SEEN).await;
    // Today is 2026-11-18. The first episode came out in 2022.
    for (later, found) in [("2026-11-19", false), ("2026-11-18", true), ("2026-10-19", true), ("2026-10-18", false)] {
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("UPDATE works SET date = ?1 WHERE title = 'Later'").bind(later).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        let lately = json!({ "field": "episode_released", "op": "in_last", "values": [30], "unit": "days" });
        assert_eq!(f.found(&limited(), "show", lately).await == [SHOW], found, "{later}");
    }
}

#[tokio::test]
async fn a_shows_episodes_a_label_hides_dont_answer_its_rules() {
    let f = fixture().await;
    later_episode(&f, SEEN).await;
    f.sql("INSERT INTO work_tags (work_id, kind, value) VALUES (x'000000000000000000000000000000cb', 'label', 'late')")
        .await;
    let rule = catalog::Rule { hidden: vec!["late".into()], ..Default::default() };
    let hides = Access::new(Some(vec![SEEN]), vec![rule]);
    for condition in [
        json!({ "field": "episode_released", "op": "after", "values": ["2026-01-01"] }),
        json!({ "field": "latest_episode", "op": "after", "values": ["2026-01-01"] }),
        json!({ "field": "resolution", "op": "is", "values": ["4k"] }),
        json!({ "field": "hdr", "op": "is", "values": [true] }),
        json!({ "field": "audio_language", "op": "is", "values": ["fra"] }),
        json!({ "field": "edition", "op": "contains", "values": ["director"] }),
    ] {
        assert_eq!(f.found(&limited(), "show", condition.clone()).await, [SHOW], "{condition}");
        assert!(f.found(&hides, "show", condition.clone()).await.is_empty(), "{condition}");
    }
}

/// A show's latest episode is the newest that's out, of those the profile
/// sees where the rule looks: as a condition, as a rule's sort and as a
/// library's. A special counts, as any episode does.
#[tokio::test]
async fn a_shows_latest_episode_is_the_newest_out_that_a_profile_sees() {
    let f = fixture().await;
    later_episode(&f, UNSEEN).await;
    let date = async |id: u128, date: Option<&str>| {
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("UPDATE works SET date = ?2 WHERE id = ?1")
            .bind(Uuid::from_u128(id))
            .bind(date)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
    };
    // Lost, whose one episode came out in 2024.
    const LOST: Uuid = Uuid::from_u128(210);
    f.sql(
        "INSERT INTO works (id, kind, parent_id, root_id, language, title, sort_title, \"index\", date, origin, seq)
         VALUES (x'000000000000000000000000000000d2', 'show', NULL, x'000000000000000000000000000000d2', 'en', 'Lost',
                 'lost', 1, '2004-09-22', 'provider', 0),
                (x'000000000000000000000000000000d3', 'season', x'000000000000000000000000000000d2',
                 x'000000000000000000000000000000d2', 'en', 'Specials', 'specials', 0, NULL, 'provider', 0),
                (x'000000000000000000000000000000d4', 'episode', x'000000000000000000000000000000d3',
                 x'000000000000000000000000000000d2', 'en', 'Pilot', 'pilot', 1, '2024-01-01', 'provider', 0)",
    )
    .await;
    f.copy(306, Uuid::from_u128(212), SEEN, 40, false).await;

    let (all, limited) = (Access::everything(), limited());
    let condition = |op: &str, value: Value, unit: Option<&str>| match unit {
        Some(unit) => json!({ "field": "latest_episode", "op": op, "values": [value], "unit": unit }),
        None => json!({ "field": "latest_episode", "op": op, "values": [value] }),
    };
    let since = condition("after", json!("2026-01-01"), None);
    let quiet = condition("not_in_last", json!(1), Some("years"));
    // Severance's second, of 2026-06-01, is in the library not seen.
    assert_eq!(f.found(&all, "show", since.clone()).await, [SHOW]);
    assert_eq!(f.found(&limited, "show", since.clone()).await, NONE);
    assert_eq!(f.found_in(&all, "show", since.clone(), RuleScope::Library(SEEN)).await, NONE);
    assert_eq!(f.found(&all, "show", quiet.clone()).await, [LOST]);
    assert_eq!(f.found(&limited, "show", quiet.clone()).await, [LOST, SHOW]);
    // Unlike one of its episodes, which its first still is.
    assert_eq!(f.found(&all, "show", condition("before", json!("2023-01-01"), None)).await, NONE);
    let any = json!({ "field": "episode_released", "op": "before", "values": ["2023-01-01"] });
    assert_eq!(f.found(&all, "show", any).await, [SHOW]);

    let cpu = jobs::CpuPool::new(1);
    let sorted = async |access: &Access, library: Option<Uuid>| -> Vec<Uuid> {
        let rule = json!({ "version": 1, "kind": "show", "sort": { "by": "latest_episode", "descending": true } });
        let rule = SmartRule::parse(&rule).unwrap();
        let scope = library.map_or(RuleScope::Everywhere, RuleScope::Library);
        let found = f.catalog.evaluate_rule(access, PROFILE, &rule, scope, 0, 10).await.unwrap();
        let found: Vec<Uuid> = found.items.iter().map(|w| w.id).collect();
        if let Some(library) = library {
            let order = LibraryOrder::named("latest_episode", true, PROFILE).unwrap();
            let (filter, page) = (WorksFilter::default(), (LibraryPlace::Start, 10));
            let window = f.catalog.library_window(&cpu, access, library, &filter, order, page).await.unwrap();
            let listed: Vec<Uuid> = window.rows.iter().map(|w| w.id).collect();
            assert_eq!(listed.iter().filter(|id| found.contains(id)).copied().collect::<Vec<_>>(), found);
        }
        found
    };
    assert_eq!(sorted(&all, None).await, [SHOW, LOST]);
    assert_eq!(sorted(&limited, None).await, [LOST, SHOW]);
    assert_eq!(sorted(&all, Some(SEEN)).await, [LOST, SHOW]);

    // Today is 2026-11-18: tomorrow's isn't out, today's is.
    date(203, Some("2026-11-19")).await;
    assert_eq!(f.found(&all, "show", since.clone()).await, NONE);
    assert_eq!(sorted(&all, None).await, [LOST, SHOW]);
    date(203, Some("2026-11-18")).await;
    assert_eq!(f.found(&all, "show", since).await, [SHOW]);
    // One with no episode dated is in neither, and last of the newest.
    date(212, None).await;
    assert_eq!(f.found(&all, "show", quiet).await, NONE);
    assert_eq!(sorted(&all, Some(SEEN)).await, [SHOW, LOST]);

    // The bar's stops are the episodes' years.
    let order = LibraryOrder::named("latest_episode", true, PROFILE).unwrap();
    let stops = f.catalog.library_letters(&cpu, &all, SEEN, &WorksFilter::default(), order).await.unwrap();
    assert_eq!(stops, [("2022".to_owned(), 1)]);
}

#[test]
fn only_a_rule_for_shows_sorts_by_the_latest_episode() {
    for kind in ["movie", "episode"] {
        let rule = json!({ "version": 1, "kind": kind, "sort": { "by": "latest_episode" } });
        let problem = SmartRule::parse(&rule).unwrap_err();
        assert_eq!((problem.part, problem.why.key()), ("sort", "catalog.rules.onlyShowsSort"));
    }
}

/// A playlist's rule that says its titles are in a library looks nowhere
/// else: a copy, a date or an episode in another doesn't count.
#[tokio::test]
async fn a_rule_naming_a_library_looks_only_there() {
    let f = fixture().await;
    let all = Access::everything();
    let library = |op: &str, ids: &[Uuid]| json!({ "field": "library", "op": op, "values": ids });
    let finest = json!({ "field": "resolution", "op": "is", "values": ["4k"] });
    let matching = async |access: &Access, matching: Value| -> Vec<Uuid> {
        let rule = SmartRule::parse(&json!({ "version": 1, "kind": "movie", "match": matching })).unwrap();
        let found = f.catalog.evaluate_rule(access, PROFILE, &rule, RuleScope::Everywhere, 0, 10).await.unwrap();
        assert_eq!(found.total, i64::try_from(found.items.len()).unwrap());
        found.items.into_iter().map(|w| w.id).collect()
    };
    assert_eq!(matching(&all, json!({ "all": [library("is", &[SEEN])] })).await, [HEAT, RONIN]);
    assert_eq!(matching(&all, json!({ "all": [library("is", &[UNSEEN])] })).await, [HEAT]);
    assert_eq!(matching(&all, json!({ "all": [library("is_not", &[UNSEEN])] })).await, [RONIN]);
    // Heat's 4K copy is in the other library.
    for (id, found) in [(SEEN, false), (UNSEEN, true)] {
        for rule in [
            json!({ "all": [library("is", &[id]), finest] }),
            json!({ "all": [finest, { "all": [library("is", &[id])] }] }),
            json!({ "any": [{ "all": [{ "any": [library("is", &[id])] }, finest] }] }),
        ] {
            assert_eq!(matching(&all, rule.clone()).await == [HEAT], found, "{rule}");
        }
    }
    assert_eq!(matching(&all, json!({ "all": [library("is", &[SEEN, UNSEEN]), finest] })).await, [HEAT]);
    // In both libraries: found by either's copies.
    let both = json!({ "all": [library("is", &[SEEN]), library("is", &[UNSEEN]), finest] });
    assert_eq!(matching(&all, both).await, [HEAT]);
    // One way of several to be found doesn't narrow the others.
    assert_eq!(matching(&all, json!({ "any": [library("is", &[SEEN]), finest] })).await, [HEAT, RONIN]);
    let or = json!({ "all": [finest, { "any": [library("is", &[SEEN]), finest] }] });
    assert_eq!(matching(&all, or).await, [HEAT]);
    // Its dates too: Heat came last to the other library.
    let first = async |library: Uuid| {
        let rule = json!({ "version": 1, "kind": "movie", "sort": { "by": "added", "descending": true }, "limit": 1,
                           "match": { "all": [{ "field": "library", "op": "is", "values": [library] }] } });
        let rule = SmartRule::parse(&rule).unwrap();
        let page = f.catalog.evaluate_rule_after(&all, PROFILE, &rule, RuleScope::Everywhere, None, None, 5, 100).await;
        page.unwrap().items[0].id
    };
    assert_eq!((first(SEEN).await, first(UNSEEN).await), (RONIN, HEAT));
}

/// A rule naming a library its profile can't see finds nothing by it, and
/// "is not" tells nothing of what's in it.
#[tokio::test]
async fn a_rule_naming_an_unseen_library_says_nothing_of_it() {
    let f = fixture().await;
    let gone = Uuid::from_u128(9);
    let condition = |op: &str, id: Uuid| json!({ "field": "library", "op": op, "values": [id] });
    for id in [UNSEEN, gone] {
        for kind in ["movie", "show", "episode"] {
            assert_eq!(f.found(&limited(), kind, condition("is", id)).await, NONE, "{kind} in {id}");
        }
        assert_eq!(f.found(&limited(), "movie", condition("is_not", id)).await, [HEAT, RONIN], "{id}");
        assert_eq!(f.found(&limited(), "show", condition("is_not", id)).await, [SHOW], "{id}");
    }
    // Nor does checking one: hidden, deleted and never there are answered alike.
    let check = async |access: &Access, id: Uuid, kind: &str, scope| {
        let rule = json!({ "version": 1, "kind": kind, "match": { "all": [condition("is", id)] } });
        match f.catalog.check_rule(access, &SmartRule::parse(&rule).unwrap(), scope, true).await {
            Ok(()) => None,
            Err(catalog::CatalogError::Rule(problem)) => {
                assert_eq!(problem.condition, [0]);
                Some((problem.part, problem.why))
            }
            Err(err) => panic!("{err}"),
        }
    };
    let everywhere = RuleScope::Everywhere;
    let missing = check(&limited(), gone, "movie", everywhere).await.unwrap();
    assert_eq!((missing.0, missing.1.key()), ("values", "catalog.rules.noSuchLibrary"));
    assert_eq!(check(&limited(), UNSEEN, "movie", everywhere).await, Some(missing.clone()));
    assert_eq!(check(&limited(), UNSEEN, "show", everywhere).await, Some(missing.clone()));
    assert_eq!(check(&Access::everything(), gone, "movie", everywhere).await, Some(missing));
    assert_eq!(check(&limited(), SEEN, "movie", everywhere).await, None);
    // A library of films has no shows.
    let kind = check(&limited(), SEEN, "show", everywhere).await.unwrap();
    assert_eq!((kind.0, kind.1.key()), ("values", "catalog.rules.kindNotHere"));
    // A collection is one library's already.
    let collection = check(&Access::everything(), SEEN, "movie", RuleScope::Library(SEEN)).await.unwrap();
    assert_eq!((collection.0, collection.1.key()), ("field", "catalog.rules.onlyPlaylists"));
}

#[tokio::test]
async fn a_requested_title_whose_last_file_goes_has_no_copies() {
    let f = fixture().await;
    f.sql(
        "INSERT INTO accounts (id, name, created) VALUES (x'00000000000000000000000000000fa0', 'Alex', 0);
         INSERT INTO profiles (id, account_id, name, role, created)
         VALUES (x'00000000000000000000000000000fa0', x'00000000000000000000000000000fa0', 'Alex', 1, 0);
         INSERT INTO requests (id, profile_id, work_id, library_id, connection_id, episodes, made, seq, title_id)
         SELECT id, x'00000000000000000000000000000fa0', id, x'00000000000000000000000000000001',
                x'0000000000000000000000000000000b', 'all', 0, 0, 1
         FROM works WHERE kind IN ('movie', 'show');
         UPDATE files SET missing_since = 1",
    )
    .await;
    for work in [HEAT, SHOW] {
        let name = |_: &str, _: &str| catalog::Named::default();
        f.catalog.forget_unplayable(&Access::everything(), work, &name, |_| false).await.unwrap().unwrap();
        let rows: Vec<(Uuid, i64, i64)> =
            sqlx::query_as("SELECT library_id, copies, reachable FROM library_works WHERE work_id = ?1")
                .bind(work)
                .fetch_all(f.db.read())
                .await
                .unwrap();
        assert_eq!(rows, [(SEEN, 0, 0)], "kept for the request alone");
        let recent = f.catalog.recently_added(&Access::everything(), SEEN, None, 10).await.unwrap();
        assert!(recent.iter().all(|w| w.id != work), "{recent:?}");
    }
}

/// Next up has a double file's two episodes as one step only through a file in
/// a library the profile sees, as a season's list does.
#[tokio::test]
async fn next_up_joins_a_double_file_by_the_copies_a_profile_sees() {
    let second = Uuid::from_u128(203);
    let (all, both) = (Access::everything(), Access::new(Some(vec![SEEN, UNSEEN]), Vec::new()));
    // The first episode's file in `double` holds the second too.
    for double in [SEEN, UNSEEN] {
        let f = fixture().await;
        later_episode(&f, double).await;
        let mut tx = f.db.write().await.unwrap();
        sqlx::query("UPDATE copies SET part_of = ?1 WHERE id = ?2")
            .bind(Uuid::from_u128(if double == SEEN { 303 } else { 304 }))
            .bind(Uuid::from_u128(305))
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        for (access, joined) in [(&all, true), (&both, true), (&limited(), double == SEEN)] {
            let first = joined.then_some(EPISODE);
            let (_, page) = f.catalog.season_episodes(access, SHOW, 1).await.unwrap().unwrap();
            assert_eq!(page.iter().map(|e| (e.id, e.follows)).collect::<Vec<_>>(), [(EPISODE, None), (second, first)]);
            let episodes = f.catalog.show_episodes(access, PROFILE, SHOW).await.unwrap();
            assert_eq!(episodes.iter().map(|e| e.follows).collect::<Vec<_>>(), [None, first]);
            let batch = f.catalog.shows_episodes_for(SHOW, &[(PROFILE, access)]).await.unwrap();
            assert_eq!(batch, [(PROFILE, episodes)]);
        }
    }
}
