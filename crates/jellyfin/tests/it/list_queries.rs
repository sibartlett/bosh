//! What `/Items` keeps and in what order, as Jellyfin 12 answers it: inside
//! collections, box sets and playlists, and for the filters apps built for
//! Jellyfin send (specs/jellyfin.md#browsing).

#![allow(clippy::unwrap_used)]

use std::collections::HashSet;

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::swiftfin::{
    Server, box_set_of, film, hex, hiding, json as body_of, limit, names, run, season, server, work,
};

/// A film's sort key here is its title's; its year gives its date.
pub(crate) async fn films(s: &Server, of: &[(u128, &str, i64)]) -> Vec<Uuid> {
    let mut made = Vec::new();
    for (n, title, year) in of {
        made.push(film(s, *n, title, *year).await);
    }
    made
}

pub(crate) fn ids(works: &[Uuid]) -> String {
    works.iter().map(|w| hex(*w)).collect::<Vec<_>>().join(",")
}

/// A collection or a playlist made as apps make one: its id.
pub(crate) async fn made(s: &Server, token: &str, uri: &str) -> String {
    let made = s.send(Method::POST, uri, None, Some(token)).await;
    assert_eq!(made.status(), StatusCode::OK, "{uri}");
    body_of(made).await["Id"].as_str().unwrap().to_owned()
}

/// Each call finds what it should, and says how many there are.
pub(crate) async fn finds(s: &Server, token: &str, table: &[(String, &[&str])]) {
    for (uri, found) in table {
        let answer = s.get(token, uri).await;
        assert_eq!(&names(answer["Items"].as_array().unwrap()), found, "{uri}");
        assert_eq!(answer["TotalRecordCount"], found.len(), "{uri}");
    }
}

#[tokio::test]
async fn what_a_list_holds_is_sorted_and_filtered_and_keeps_its_order_unasked() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let loop_ = work(&s.db, "episode", "Half Loop").await;
    let films = films(&s, &[(90, "Zulu", 2001), (91, "Alpha", 2005)]).await;
    let (zulu, alpha) = (films[0], films[1]);
    box_set_of(&s, 77, &films).await;
    for work in [severance, alpha] {
        s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(work)), None, Some(&token)).await;
    }
    s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(zulu)), None, Some(&token)).await;
    let holds = ids(&[severance, zulu, bluey, alpha, loop_]);
    let collection = made(&s, &token, &format!("/Collections?name=Mixed&ids={holds}")).await;
    let holds = ids(&[zulu, severance, loop_, zulu, alpha]);
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={holds}")).await;
    let set = hex(Uuid::from_u128(77));
    let of = |parent: &str, asked: &str| format!("/Items?ParentId={parent}&{asked}");
    let whole = &["Severance", "Zulu", "Bluey", "Alpha", "Half Loop"][..];
    let by_date = &["Severance", "Half Loop", "Bluey", "Alpha", "Zulu"][..];
    finds(
        &s,
        &token,
        &[
            // Its own order, unless a sort Bosh has is asked for.
            (of(&collection, ""), whole),
            (of(&collection, "SortBy=Default&SortOrder=Descending"), whole),
            (of(&collection, "IsMissing=false&EnableTotalRecordCount=false"), whole),
            (of(&set, ""), &["Zulu", "Alpha"]),
            (of(&playlist, ""), &["Zulu", "Severance", "Half Loop", "Zulu", "Alpha"]),
            (of(&collection, "SortBy=SortName"), &["Alpha", "Bluey", "Severance", "Half Loop", "Zulu"]),
            (
                of(&collection, "SortBy=SortName&SortOrder=Descending"),
                &["Zulu", "Half Loop", "Severance", "Bluey", "Alpha"],
            ),
            // Severance and Half Loop came out the same day: as the list
            // has them, either way.
            (of(&collection, "SortBy=PremiereDate"), &["Zulu", "Alpha", "Bluey", "Severance", "Half Loop"]),
            (of(&collection, "SortBy=PremiereDate&SortOrder=Descending"), by_date),
            // Each sort in turn, each its own way.
            (
                of(&collection, "SortBy=IsFavoriteOrLiked,SortName&SortOrder=Descending,Ascending"),
                &["Alpha", "Severance", "Bluey", "Half Loop", "Zulu"],
            ),
            (
                of(&collection, "SortBy=PremiereDate,SortName&SortOrder=Descending"),
                &["Half Loop", "Severance", "Bluey", "Alpha", "Zulu"],
            ),
            (of(&set, "SortBy=SortName"), &["Alpha", "Zulu"]),
            (of(&playlist, "SortBy=SortName"), &["Alpha", "Severance", "Half Loop", "Zulu", "Zulu"]),
            // Filtered, in its order, or sorted too.
            (of(&collection, "Filters=IsFavorite"), &["Severance", "Alpha"]),
            (of(&playlist, "IsFavorite=true"), &["Severance", "Alpha"]),
            (of(&set, "IsFavorite=true"), &["Alpha"]),
            (of(&collection, "Filters=IsPlayed"), &["Zulu"]),
            (of(&playlist, "Filters=IsPlayed"), &["Zulu", "Zulu"]),
            (of(&collection, "Genres=Comedy"), &["Severance", "Bluey", "Half Loop"]),
            (of(&collection, "Genres=Comedy&SortBy=PremiereDate"), &["Bluey", "Severance", "Half Loop"]),
            (of(&collection, "Years=2001|2005"), &["Zulu", "Alpha"]),
            (of(&collection, "NameStartsWith=a"), &["Alpha"]),
            (of(&collection, "SearchTerm=loop%20"), &["Half Loop"]),
            (of(&playlist, &format!("ExcludeItemIds={}", hex(zulu))), &["Severance", "Half Loop", "Alpha"]),
            (of(&collection, "Filters=IsNotFolder"), &["Zulu", "Alpha", "Half Loop"]),
            (of(&collection, "Filters=IsFolder"), &["Severance", "Bluey"]),
            (of(&collection, "IncludeItemTypes=Movie&SortBy=SortName"), &["Alpha", "Zulu"]),
            (of(&collection, "IsMissing=true"), &[]),
            // Opened, then sorted.
            (
                of(&collection, "Recursive=true&Filters=IsNotFolder&SortBy=SortName"),
                &[
                    "Alpha",
                    "Magic Xylophone",
                    "Good News About Hell",
                    "Half Loop",
                    "In Perpetuity",
                    "Main Title",
                    "Zulu",
                ],
            ),
            (of(&collection, "Recursive=true&Filters=IsNotFolder,IsFavorite"), &["Alpha"]),
            (
                of(&collection, "Recursive=true&IncludeItemTypes=Season&SortBy=SortName"),
                &["Season 1", "Specials", "Season 1"],
            ),
            (of(&collection, "Recursive=true&IncludeItemTypes=Season&IsPlayed=true"), &[]),
            (of(&collection, "Recursive=true&IncludeItemTypes=Season&IsSeries=false"), &[]),
            (
                of(&collection, "Recursive=true&IncludeItemTypes=Season,Movie&SortBy=IsFolder,SortName"),
                &["Alpha", "Zulu", "Season 1", "Specials", "Season 1"],
            ),
            // Its own route takes neither, as Jellyfin's doesn't.
            (
                format!("/Playlists/{playlist}/Items?SortBy=SortName&Filters=IsFavorite"),
                &["Zulu", "Severance", "Half Loop", "Zulu", "Alpha"],
            ),
        ],
    )
    .await;
    // What's alike keeps the list's order past the first page too, and each
    // page says how many there are.
    for start in 0..6 {
        let asked = format!("SortBy=PremiereDate&SortOrder=Descending&StartIndex={start}&Limit=2");
        let answer = s.get(&token, &of(&collection, &asked)).await;
        let page: Vec<&str> = by_date.iter().skip(start).take(2).copied().collect();
        assert_eq!(names(answer["Items"].as_array().unwrap()), page, "{start}");
        assert_eq!(answer["TotalRecordCount"], 5, "{start}");
    }

    // An episode whose file is gone is sorted with the rest it's listed
    // with, not dropped.
    let gone = "DELETE FROM copies WHERE work_id = ?1";
    run(&s.db, gone, loop_).await;
    run(&s.db, "UPDATE library_works SET copies = 0 WHERE work_id = ?1", loop_).await;
    finds(
        &s,
        &token,
        &[(of(&collection, ""), whole), (of(&collection, "SortBy=PremiereDate&SortOrder=Descending"), by_date)],
    )
    .await;

    // What the profile's limits hide is in none of it, nor counted.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    finds(
        &s,
        &token,
        &[
            (of(&collection, "SortBy=SortName"), &["Alpha", "Bluey", "Zulu"]),
            (of(&collection, "Filters=IsFavorite"), &["Alpha"]),
            (of(&collection, "Genres=Comedy"), &["Bluey"]),
            (of(&playlist, "SortBy=PremiereDate"), &["Zulu", "Zulu", "Alpha"]),
            (
                of(&collection, "Recursive=true&Filters=IsNotFolder&SortBy=SortName"),
                &["Alpha", "Magic Xylophone", "Zulu"],
            ),
        ],
    )
    .await;
    let other = limits::Limits { libraries: Some(vec![Uuid::from_u128(5)]), ..limits::Limits::default() };
    limit(&s, &user, other).await;
    finds(&s, &token, &[(of(&playlist, "SortBy=SortName"), &[]), (of(&playlist, "SortBy=Random"), &[])]).await;
}

#[tokio::test]
async fn a_shuffled_list_pages_through_every_entry_once() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let mut held = Vec::new();
    for n in 0..24 {
        held.push(film(&s, 500 + n, &format!("Film {n}"), 2000).await);
    }
    let set: Vec<Uuid> = held.clone();
    // One film three times over.
    held.extend([held[3], held[3]]);
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={}", ids(&held))).await;
    let collection = made(&s, &token, &format!("/Collections?name=Films&ids={}", ids(&set))).await;
    let shuffled = async |parent: &str, key: &str, count: usize| {
        let mut all = Vec::new();
        for start in (0..count).step_by(7) {
            // Each page leaves out nothing but what's asked: an app that
            // names what it's shown misses none either.
            let uri = format!("/Items?ParentId={parent}&SortBy=Random&Limit=7&StartIndex={start}");
            let answer = s.get(&token, &uri).await;
            assert_eq!(answer["TotalRecordCount"], count, "{uri}");
            all.extend(answer["Items"].as_array().unwrap().iter().map(|i| i[key].as_str().unwrap().to_owned()));
        }
        assert_eq!(all.len(), count);
        assert_eq!(all.iter().collect::<HashSet<_>>().len(), count, "none twice");
        all
    };
    let entries = shuffled(&playlist, "PlaylistItemId", 26).await;
    let own = s.items(&token, &format!("/Playlists/{playlist}/Items")).await;
    let own: Vec<&str> = own.iter().map(|i| i["PlaylistItemId"].as_str().unwrap()).collect();
    assert_ne!(entries, own, "shuffled");
    let first = shuffled(&collection, "Id", 24).await;
    assert_ne!(first, shuffled(&collection, "Id", 24).await, "shuffled anew from its first page");
    // A smart playlist's entries have no ids of their own.
    let rule = json!({ "version": 1, "kind": "movie", "match": { "all": [
        { "field": "year", "op": "is", "values": [2000] } ] } });
    let rule = catalog::SmartRule::parse(&rule).unwrap();
    let profile = Uuid::parse_str(&user).unwrap();
    let everything = catalog::Access::everything();
    let smart = s.catalog.add_playlist(&everything, profile, "Smart", Some(&rule), &[]).await.unwrap();
    let smart = hex(smart.id);
    let first = shuffled(&smart, "Id", 24).await;
    assert_ne!(first, shuffled(&smart, "Id", 24).await, "shuffled anew");
    // Favorites first, each part shuffled.
    for film in &set[..4] {
        s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(*film)), None, Some(&token)).await;
    }
    let uri = format!("/Items?ParentId={collection}&SortBy=IsFavoriteOrLiked,Random&SortOrder=Descending");
    let found = s.items(&token, &uri).await;
    let liked: Vec<bool> = found.iter().map(|i| i["UserData"]["IsFavorite"].as_bool().unwrap()).collect();
    assert!(liked[..4].iter().all(|l| *l) && !liked[4..].iter().any(|l| *l), "{liked:?}");
    // A hidden film is in no page, nor counted.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", held[3]).await;
    limit(&s, &user, hiding("Gore")).await;
    let left = shuffled(&playlist, "Id", 23).await;
    assert!(!left.contains(&hex(held[3])));
}

#[tokio::test]
async fn item_types_search_a_library_and_whats_begun_and_names_are_found() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let library = hex(s.library);
    let severance = work(&s.db, "show", "Severance").await;
    films(&s, &[(90, "Alpha", 2005), (91, "Zulu", 2001)]).await;
    for title in ["Half Loop", "Magic Xylophone"] {
        s.play(&token, &user, work(&s.db, "episode", title).await, 330_000).await;
    }
    let sql = "INSERT INTO progress (profile_id, work_id, position, duration, updated, seq)
               SELECT id, ?1, 600000, 1500000, 1, 0 FROM profiles";
    run(&s.db, sql, Uuid::from_u128(90)).await;
    let collection = made(&s, &token, &format!("/Collections?name=The%20Office&ids={}", hex(severance))).await;
    made(&s, &token, &format!("/Playlists?name=Office%20Party&ids={}", hex(severance))).await;
    let of = |asked: &str| format!("/Items?ParentId={library}&{asked}");
    let episodes = &["Magic Xylophone", "Good News About Hell", "Half Loop", "In Perpetuity", "Main Title"][..];
    let begun = &["Alpha", "Magic Xylophone", "Half Loop"][..];
    let table: Vec<(String, &[&str])> = vec![
        // `ItemsController`: `Recursive` unsaid is so where item types are.
        (of("IncludeItemTypes=Episode"), episodes),
        (of("IncludeItemTypes=Episode&Recursive=true"), episodes),
        (of("IncludeItemTypes=Episode&Recursive=false"), &[]),
        (of("IncludeItemTypes=Season"), &["Season 1", "Specials", "Season 1"]),
        (of("IncludeItemTypes=Series"), &["Bluey", "Severance"]),
        // Media types don't.
        (of("MediaTypes=Audio"), &[]),
        // What's begun, films and episodes, wherever it's looked for.
        ("/Items?Recursive=true&Filters=IsResumable".into(), begun),
        ("/Items?IsResumable=true".into(), begun),
        ("/Items?Recursive=true&Filters=IsResumable&ExcludeItemTypes=Movie".into(), &begun[1..]),
        ("/Items?Recursive=true&Filters=IsResumable&IncludeItemTypes=Movie".into(), &begun[..1]),
        (of("Recursive=true&Filters=IsResumable&SortBy=SortName"), &begun[1..]),
        (format!("/Items?ParentId={collection}&Recursive=true&Filters=IsResumable"), &["Half Loop"]),
        // A space typed after the last word.
        ("/Items?Recursive=true&IncludeItemTypes=Season&SearchTerm=specials%20".into(), &["Specials"]),
        ("/Items?Recursive=true&IncludeItemTypes=BoxSet&SearchTerm=%20office%20".into(), &["The Office"]),
        ("/Items?Recursive=true&IncludeItemTypes=Playlist&SearchTerm=office%20".into(), &["Office Party"]),
        (
            "/Items?Recursive=true&IncludeItemTypes=BoxSet,Playlist&SearchTerm=%20".into(),
            &["The Office", "Office Party"],
        ),
    ];
    finds(&s, &token, &table).await;

    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    finds(
        &s,
        &token,
        &[
            (of("IncludeItemTypes=Episode"), &["Magic Xylophone"]),
            (of("IncludeItemTypes=Season"), &["Season 1"]),
            ("/Items?Recursive=true&Filters=IsResumable".into(), &["Alpha", "Magic Xylophone"]),
            ("/Items?Recursive=true&IncludeItemTypes=Season&SearchTerm=specials%20".into(), &[]),
            // It holds nothing this profile sees.
            ("/Items?Recursive=true&IncludeItemTypes=BoxSet&SearchTerm=office%20".into(), &[]),
        ],
    )
    .await;
}

/// A search inside a list finds a season as it finds the other titles there:
/// by its words in any order, whatever their accents, the nearest first
/// (specs/jellyfin.md#browsing).
#[tokio::test]
async fn a_search_inside_a_list_finds_seasons_as_it_finds_titles() {
    const SUMMER: &str = "Été à l’Île Kier";
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    run(&s.db, "UPDATE works SET title = 'Été à l’Île Kier' WHERE id = ?1", season(&s.db, severance, 1).await).await;
    run(&s.db, "UPDATE works SET title = 'Kier' WHERE id = ?1", season(&s.db, bluey, 1).await).await;
    let film = films(&s, &[(90, "Kier Été", 2001)]).await[0];
    let holds = ids(&[severance, bluey, film]);
    let collection = made(&s, &token, &format!("/Collections?name=Mixed&ids={holds}")).await;
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={holds}")).await;
    for list in [&collection, &playlist] {
        let of = |types: &str, term: &str| {
            format!("/Items?ParentId={list}&Recursive=true&IncludeItemTypes={types}&SearchTerm={term}")
        };
        let table: Vec<(String, &[&str])> = vec![
            (of("Season", "%C3%89t%C3%A9"), &[SUMMER]),
            (of("Season", "ete"), &[SUMMER]),
            (of("Season", "KIER%20lile"), &[SUMMER]),
            (of("Season", "a%20l%27ile%20k"), &[SUMMER]),
            (of("Season", "ier"), &[SUMMER, "Kier"]),
            (of("Season", "ete%20paris"), &[]),
            (of("Season", "good%20news"), &[]),
            // The nearest first, and of those as near the list's order, or
            // the sort asked for.
            (of("Season", "kier"), &["Kier", SUMMER]),
            (of("Season", "kier&SortBy=SortName&SortOrder=Descending"), &["Kier", SUMMER]),
            (of("Season,Movie", "kier"), &["Kier", "Kier Été", SUMMER]),
            (of("Season,Movie,Episode", "ete"), &[SUMMER, "Kier Été"]),
            (of("Season,Movie,Episode", "news%20good"), &["Good News About Hell"]),
            // With the filters of a list.
            (of("Season", "kier&Genres=Animation"), &["Kier"]),
            (of("Season", &format!("kier&ExcludeItemIds={}", hex(bluey))), &["Kier", SUMMER]),
        ];
        finds(&s, &token, &table).await;
        // Each page is of all it finds.
        for (start, page) in [(0, &["Kier"][..]), (1, &["Kier Été"]), (2, &[SUMMER]), (3, &[])] {
            let uri = of("Season,Movie", &format!("kier&StartIndex={start}&Limit=1"));
            let answer = s.get(&token, &uri).await;
            assert_eq!(names(answer["Items"].as_array().unwrap()), page, "{uri}");
            assert_eq!(answer["TotalRecordCount"], 3, "{uri}");
        }
    }
    // As the same search of every library does.
    let everywhere = "/Items?Recursive=true&IncludeItemTypes=Season&SearchTerm=kier";
    finds(&s, &token, &[(everywhere.into(), &["Kier", SUMMER])]).await;

    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    let seen = format!("/Items?ParentId={playlist}&Recursive=true&IncludeItemTypes=Season&SearchTerm=kier");
    finds(&s, &token, &[(seen, &["Kier"])]).await;
}

/// A library of its own with one file, of Severance's first episode and
/// `second`: its id.
async fn double_file(s: &Server, second: &str) -> Uuid {
    let two = Uuid::from_u128(0x7702);
    let mut tx = s.db.write().await.unwrap();
    for sql in [
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, 'More TV', 'shows', 9, 'en', 'US', 0, 0)",
        "INSERT INTO locations (id, library_id, connection_id, root, position)
         SELECT ?1, ?1, connection_id, '/more', 1 FROM locations LIMIT 1",
        "INSERT INTO files (id, location_id, path, size, change_seq, added) VALUES (?1, ?1, 'both.mkv', 1, 0, 0)",
        "INSERT INTO copies (id, work_id, origin, added, seq)
         SELECT ?1, id, 'scanned', 0, 0 FROM works WHERE title = 'Good News About Hell'",
        "INSERT INTO copies (id, work_id, origin, added, seq, part_of)
         SELECT id, id, 'scanned', 0, 0, ?1 FROM works WHERE title = ?2",
        "INSERT INTO copy_parts (copy_id, position, file_id)
         SELECT id, 1, ?1 FROM copies WHERE id = ?1 OR part_of = ?1",
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
         SELECT ?1, id, parent_id, root_id, kind, 1, 1, 0 FROM works
         WHERE title IN ('Severance', 'Good News About Hell', ?2)",
    ] {
        let query = sqlx::query(sql).bind(two);
        let query = if sql.contains("?2") { query.bind(second) } else { query };
        query.execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    two
}

/// A search by an episode of a double file: the file's item answers for both,
/// in the libraries searched.
#[tokio::test]
async fn a_double_files_item_is_found_by_either_episode() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    // Severance's fifth, in a file with its first, in a library of its own.
    let two = double_file(&s, "The Grim Barbarity").await;
    for sql in [
        "INSERT INTO people (id, name, sort_name, language, seq) VALUES (?1, 'Guest Star', 'star', 'en', 0)",
        "INSERT INTO credits (work_id, person_id, role, character, position, source)
         SELECT id, ?1, 'actor', 'Guest', 0, 'provider' FROM works WHERE title = 'The Grim Barbarity'",
    ] {
        run(&s.db, sql, two).await;
    }
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={}", hex(first))).await;
    let season_1 = hex(season(&s.db, work(&s.db, "show", "Severance").await, 1).await);
    let everywhere = "/Items?Recursive=true";
    let asked = [
        format!("{everywhere}&IncludeItemTypes=Episode&SearchTerm=barbarity"),
        // With seasons, both are found through their shows.
        format!("{everywhere}&IncludeItemTypes=Season,Episode&SearchTerm=barbarity"),
        format!("/Items?ParentId={season_1}&SearchTerm=barbarity"),
        format!("/Items?ParentId={playlist}&IncludeItemTypes=Episode&SearchTerm=barbarity"),
        format!("{everywhere}&IncludeItemTypes=Episode&PersonIds={}", hex(two)),
    ];
    let of = |found: &'static [&'static str]| -> Vec<(String, &[&str])> {
        asked.iter().map(|uri| (uri.clone(), found)).collect()
    };
    let its_library = |library: Uuid, types: &str| {
        format!("/Items?ParentId={}&Recursive=true&IncludeItemTypes={types}&SearchTerm=barbarity", hex(library))
    };
    finds(&s, &token, &of(&["Good News About Hell"])).await;
    for types in ["Episode", "Season,Episode"] {
        let table: [(String, &[&str]); 2] =
            [(its_library(two, types), &["Good News About Hell"]), (its_library(s.library, types), &[])];
        finds(&s, &token, &table).await;
    }
    let missing = format!("/Items?ParentId={season_1}&IsMissing=true");
    finds(&s, &token, &[(missing.clone(), &[])]).await;

    let one = limits::Limits { libraries: Some(vec![s.library]), ..limits::Limits::default() };
    limit(&s, &user, one).await;
    finds(&s, &token, &of(&[])).await;
    finds(&s, &token, &[(missing, &["The Grim Barbarity"])]).await;
}

/// A double file's second episode is an item of its own when the profile sees
/// a file of its own of it, in every list, the counts and Next Up; else it's
/// in its first's.
#[tokio::test]
async fn a_double_files_second_is_an_item_by_the_copies_a_profile_sees() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let season_1 = hex(season(&s.db, severance, 1).await);
    // Severance's first two, each in a file of its own in the first library,
    // in one file in a library of its own.
    let two = double_file(&s, "Half Loop").await;
    s.catalog.mark_watched(Uuid::parse_str(&user).unwrap(), first, catalog::Mark::Watched).await.unwrap();

    let apart = &["Good News About Hell", "Half Loop", "In Perpetuity"][..];
    let joined = &["Good News About Hell"][..];
    let show = hex(severance);
    for (libraries, listed, unwatched, next) in [
        (None, apart, 2, &["Half Loop"][..]),
        (Some(vec![s.library, two]), apart, 2, &["Half Loop"][..]),
        (Some(vec![two]), joined, 0, &[][..]),
        (Some(vec![s.library]), apart, 2, &["Half Loop"][..]),
    ] {
        limit(&s, &user, limits::Limits { libraries: libraries.clone(), ..limits::Limits::default() }).await;
        finds(
            &s,
            &token,
            &[
                (format!("/Shows/{show}/Episodes?seasonId={season_1}&isMissing=false"), listed),
                (format!("/Items?ParentId={season_1}&IsMissing=false"), listed),
                (
                    format!("/Items?ParentId={season_1}&Recursive=true&IncludeItemTypes=Episode&SortBy=IndexNumber"),
                    listed,
                ),
                (format!("/Shows/NextUp?seriesId={show}"), next),
            ],
        )
        .await;
        let user_data = s.get(&token, &format!("/Items/{show}")).await["UserData"].clone();
        assert_eq!(user_data["UnplayedItemCount"], unwatched, "{libraries:?}");
        assert_eq!(user_data["Played"], unwatched == 0, "{libraries:?}");
    }
}

/// A file is hidden with any one of its episodes, the first, the middle or
/// the last: none is in a list, a count or an answer by its id.
#[tokio::test]
async fn a_file_is_hidden_with_any_one_of_its_episodes() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let season_1 = hex(season(&s.db, severance, 1).await);
    let show = hex(severance);
    // The file of the third and fourth has the fifth too.
    let fifth = work(&s.db, "episode", "The Grim Barbarity").await;
    for sql in [
        "INSERT INTO copies (id, work_id, origin, added, seq, part_of)
         SELECT ?1, ?1, 'scanned', 0, 0, part_of FROM copies WHERE part_of IS NOT NULL",
        "INSERT INTO copy_parts (copy_id, position, file_id)
         SELECT ?1, 1, p.file_id FROM copy_parts p JOIN copies c ON c.part_of = p.copy_id WHERE c.id = ?1",
        "INSERT INTO library_works (library_id, work_id, parent_id, root_id, kind, copies, reachable, added)
         SELECT lw.library_id, ?1, lw.parent_id, lw.root_id, lw.kind, 1, 1, 0 FROM library_works lw
         JOIN works w ON w.id = lw.work_id WHERE w.title = 'In Perpetuity'",
    ] {
        run(&s.db, sql, fifth).await;
    }
    let titles = ["In Perpetuity", "The You You Are", "The Grim Barbarity"];
    let profile = Uuid::parse_str(&user).unwrap();
    for title in ["Good News About Hell", "Half Loop"] {
        let episode = work(&s.db, "episode", title).await;
        s.catalog.mark_watched(profile, episode, catalog::Mark::Watched).await.unwrap();
    }
    let lists = |rest: &'static [&'static str], next: &'static [&'static str], file: &'static [&'static str]| {
        vec![
            (format!("/Shows/{show}/Episodes?seasonId={season_1}&isMissing=false"), rest),
            (format!("/Items?ParentId={season_1}&IsMissing=false"), rest),
            (format!("/Items?ParentId={season_1}&Recursive=true&IncludeItemTypes=Episode&SortBy=IndexNumber"), rest),
            (format!("/Shows/{show}/Episodes?seasonId={season_1}&isMissing=true"), &[][..]),
            (format!("/Items?ParentId={season_1}&IsMissing=true"), &[][..]),
            (format!("/Shows/NextUp?seriesId={show}"), next),
            ("/Shows/NextUp".to_owned(), next),
            ("/Items?Recursive=true&IncludeItemTypes=Episode&SearchTerm=perpetuity".to_owned(), file),
            ("/Items?Recursive=true&IncludeItemTypes=Episode&SearchTerm=you%20you".to_owned(), file),
            ("/Items?Recursive=true&IncludeItemTypes=Episode&SearchTerm=barbarity".to_owned(), file),
        ]
    };
    let whole = &["Good News About Hell", "Half Loop", "In Perpetuity"][..];
    let first = &["In Perpetuity"][..];
    finds(&s, &token, &lists(whole, first, first)).await;
    limit(&s, &user, hiding("Gore")).await;
    finds(&s, &token, &lists(whole, first, first)).await;
    for hidden in titles {
        run(&s.db, "DELETE FROM work_tags WHERE kind = 'label' AND ?1 IS NOT NULL", severance).await;
        let episode = work(&s.db, "episode", hidden).await;
        run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", episode).await;
        finds(&s, &token, &lists(&["Good News About Hell", "Half Loop"], &[], &[])).await;
        for at in [&show, &season_1] {
            let opened = s.get(&token, &format!("/Items/{at}")).await;
            assert_eq!(opened["UserData"]["UnplayedItemCount"], 0, "{hidden}");
        }
        assert_eq!(s.get(&token, &format!("/Items/{season_1}")).await["ChildCount"], 2, "{hidden}");
        let latest = s.get(&token, "/Items/Latest?groupItems=false").await;
        assert!(!names(latest.as_array().unwrap()).iter().any(|name| titles.contains(name)), "{hidden}: {latest}");
        for title in titles {
            let id = hex(work(&s.db, "episode", title).await);
            // Not one of too many asked for in a minute.
            s.clock.advance(std::time::Duration::from_secs(60));
            assert!(s.items(&token, &format!("/Items?ids={id}")).await.is_empty(), "{title} with {hidden}");
            for (method, uri) in [
                (Method::GET, format!("/Users/{user}/Items/{id}")),
                (Method::POST, format!("/Items/{id}/PlaybackInfo?UserId={user}")),
                (Method::GET, format!("/Items/{id}/Images/Primary")),
                (Method::POST, format!("/UserPlayedItems/{id}")),
                (Method::GET, format!("/Videos/{id}/stream?static=true")),
                (Method::GET, format!("/Items/{id}/Download")),
            ] {
                let answer = s.send(method.clone(), &uri, None, Some(&token)).await;
                assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{title} with {hidden}: {method} {uri}");
            }
        }
    }
}

/// An episode of a hidden file is an item by a file of its own, the only one
/// it's played from.
#[tokio::test]
async fn an_episode_of_a_hidden_file_is_an_item_by_a_file_of_its_own() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let [first, second] =
        [work(&s.db, "episode", "Good News About Hell").await, work(&s.db, "episode", "Half Loop").await];
    let season_1 = hex(season(&s.db, work(&s.db, "show", "Severance").await, 1).await);
    double_file(&s, "Half Loop").await;
    limit(&s, &user, hiding("Gore")).await;
    let sources = async |id: Uuid| {
        let item = s.get(&token, &format!("/Users/{user}/Items/{}", hex(id))).await;
        assert!(item.get("IndexNumberEnd").is_none(), "{item}");
        item["MediaSources"].as_array().unwrap().len()
    };
    assert_eq!([sources(first).await, sources(second).await], [2, 2]);
    for (hidden, other, left) in
        [(first, second, ["Half Loop", "In Perpetuity"]), (second, first, ["Good News About Hell", "In Perpetuity"])]
    {
        run(&s.db, "DELETE FROM work_tags WHERE kind = 'label' AND ?1 IS NOT NULL", first).await;
        run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", hidden).await;
        finds(&s, &token, &[(format!("/Items?ParentId={season_1}&IsMissing=false"), &left)]).await;
        assert_eq!(sources(other).await, 1);
    }
}

/// The filters apps send that Bosh once left out, listing everything
/// (Jellyfin 12's `BaseItemRepository.TranslateQuery`).
#[tokio::test]
async fn a_filter_apps_send_is_applied_or_finds_nothing_never_everything() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let film = films(&s, &[(90, "Film", 2001)]).await[0];
    run(&s.db, "UPDATE works SET audience_rating = 9.1, critic_rating = 6.5 WHERE id = ?1", film).await;
    // In HD, but for one episode in 4K, which is also the only one with
    // subtitles beside what each file has.
    run(&s.db, "UPDATE files SET width = 1920, height = 1080 WHERE ?1 IS NOT NULL", film).await;
    let sql = "UPDATE files SET width = 3840, height = 2160 WHERE id IN
               (SELECT p.file_id FROM copy_parts p JOIN copies c ON c.id = p.copy_id WHERE c.work_id = ?1)";
    run(&s.db, sql, first).await;
    run(&s.db, "DELETE FROM file_tracks WHERE kind = 'subtitle' AND ?1 IS NOT NULL", film).await;
    made(&s, &token, &format!("/Collections?name=Mixed&ids={}", hex(severance))).await;
    let titles = |asked: &str| format!("/Items?Recursive=true&IncludeItemTypes=Movie,Series&{asked}");
    let episodes = |asked: &str| format!("/Items?Recursive=true&IncludeItemTypes=Episode&{asked}");
    let sets = |asked: &str| format!("/Items?Recursive=true&IncludeItemTypes=BoxSet&{asked}");
    let all = &["Bluey", "Film", "Severance"][..];
    let table: Vec<(String, &[&str])> = vec![
        // What apps send with every list changes nothing.
        (
            titles(
                "CollapseBoxSetItems=false&ExcludeLocationTypes=Virtual&IsPlaceHolder=false&IsVirtualUnaired=false\
                 &IsMissing=false&EnableTotalRecordCount=false&ImageTypeLimit=1&EnableImageTypes=Primary",
            ),
            all,
        ),
        (titles("MaxOfficialRating=&ImageTypes=&ArtistIds=&AlbumArtistIds=&VideoTypes=&SeriesStatus=&IsHd="), all),
        (titles("HasTrailer=false&Is3D=false&VideoTypes=VideoFile&HasParentalRating="), all),
        // An app's own age limit (a screensaver's, a backdrop's): a rating,
        // or an age. One with no rating stays, as in Jellyfin, unless only
        // those rated are asked for.
        (titles("MaxOfficialRating=PG-13"), &["Bluey", "Film"]),
        (titles("MaxOfficialRating=13&HasParentalRating=true"), &["Bluey"]),
        (titles("MaxOfficialRating=TV-MA"), all),
        // A number is an age, however high.
        (titles("MaxOfficialRating=99"), all),
        (titles("MaxOfficialRating=9999999999"), all),
        (titles("MaxOfficialRating=25%2B&HasSubtitles=%20"), all),
        (titles("MaxOfficialRating=NR"), all),
        // One that can't be read is the strictest, not none.
        (titles("MaxOfficialRating=nonsense"), &["Bluey", "Film"]),
        (titles("MinOfficialRating=TV-14&HasParentalRating=true"), &["Severance"]),
        (titles("HasParentalRating=false"), &["Film"]),
        (episodes("MaxOfficialRating=PG"), &["Magic Xylophone"]),
        ("/Items?Recursive=true&IncludeItemTypes=Season&MaxOfficialRating=PG".into(), &["Season 1"]),
        (sets("MaxOfficialRating=PG"), &[]),
        (titles("ImageTypes=Backdrop"), &["Severance"]),
        (titles("ImageTypes=Backdrop&SortBy=Random&MaxOfficialRating=PG-13"), &[]),
        (titles("ImageTypes=Banner,Menu"), &[]),
        (episodes("ImageTypes=Primary"), &["Good News About Hell"]),
        (titles("Is4K=true"), &["Severance"]),
        (episodes("MinWidth=3840"), &["Good News About Hell"]),
        (episodes("MinHeight=2160"), &["Good News About Hell"]),
        (episodes("MinWidth=3841"), &[]),
        (episodes("MinHeight=2161"), &[]),
        (titles("MinHeight=2160&MinWidth=3840"), &[]),
        ("/Items?MinWidth=3840".into(), &["Good News About Hell"]),
        (titles("IsHd=true"), &["Bluey", "Severance"]),
        (titles("IsHd=false"), &[]),
        (titles("IsHd=false&Is4K=true"), &["Severance"]),
        (episodes("Is4K=true"), &["Good News About Hell"]),
        (titles("HasSubtitles=true"), &["Severance"]),
        (titles("HasSubtitles=false"), &["Bluey", "Film"]),
        (titles("HasSubtitles=false&SubtitleLanguages=fre"), &["Bluey", "Film"]),
        (
            "/Items?Recursive=true&IncludeItemTypes=Season&HasSubtitles=false&SubtitleLanguages=fre".into(),
            &["Season 1", "Specials"],
        ),
        (
            "/Items?Recursive=true&IncludeItemTypes=Season,Episode&SortBy=IsFolder".into(),
            &[
                "Magic Xylophone",
                "Good News About Hell",
                "Half Loop",
                "In Perpetuity",
                "Main Title",
                "Season 1",
                "Specials",
                "Season 1",
            ],
        ),
        (
            "/Items?Recursive=true&IncludeItemTypes=Season,Episode&SortBy=IsFolder&SortOrder=Descending".into(),
            &[
                "Season 1",
                "Specials",
                "Season 1",
                "Magic Xylophone",
                "Good News About Hell",
                "Half Loop",
                "In Perpetuity",
                "Main Title",
            ],
        ),
        ("/Items?Recursive=true&ParentIndexNumber=%20".into(), all),
        (titles("SeriesStatus=Continuing"), &["Severance"]),
        (titles("SeriesStatus=Continuing,Ended&Genres=Animation"), &["Bluey"]),
        (titles("SeriesStatus=Unreleased"), &[]),
        (episodes("ParentIndexNumber=0"), &["Main Title"]),
        (format!("/Items?ParentId={}&Recursive=true&ParentIndexNumber=0", hex(s.library)), &["Main Title"]),
        (
            format!("/Items?ParentId={}&Recursive=true&IncludeItemTypes=Episode&ParentIndexNumber=0", hex(severance)),
            &["Main Title"],
        ),
        (episodes("IsUnaired=true"), &[]),
        (titles("IsUnaired=false"), all),
        (titles("MinCommunityRating=9"), &["Film"]),
        (titles("MinCriticRating=65"), &["Film"]),
        (titles("MinCriticRating=66"), &[]),
        (titles("MinPremiereDate=2001-06-01T00:00:00Z&MaxPremiereDate=2018-10-01"), &["Bluey", "Film"]),
        // What can't be read limits nothing it could be: none are listed.
        (titles("MinCommunityRating=7,5"), &[]),
        (titles("MinPremiereDate=2001"), &[]),
        (episodes("ParentIndexNumber=one"), &[]),
        // What no title here has.
        (titles("IsPlaceHolder=true"), &[]),
        (titles("Artists=Queen"), &[]),
        (titles("HasTrailer=true"), &[]),
        (titles("HasSpecialFeature=true"), &[]),
        (titles("HasThemeSong=true"), &[]),
        (titles("HasThemeVideo=true"), &[]),
        (titles("Is3D=true"), &[]),
        (titles("VideoTypes=BluRay,Dvd"), &[]),
        (titles(&format!("ArtistIds={}", hex(film))), &[]),
        ("/Items?Recursive=true&Filters=IsFolder".into(), &["Bluey", "Severance"]),
        (
            "/Items?Recursive=true&Filters=IsNotFolder&SortBy=SortName".into(),
            &["Magic Xylophone", "Film", "Good News About Hell", "Half Loop", "In Perpetuity", "Main Title"],
        ),
        // A collection has none of what's asked of titles, and has a name.
        (sets("Filters=IsFavorite"), &[]),
        (sets("Genres=Drama"), &[]),
        (sets("IsPlayed=true"), &[]),
        (sets("IsPlayed=false&IsMissing=false&SortBy=SortName"), &["Mixed"]),
        // They have pictures, as a library's card in Streamyfin asks.
        (sets("ImageTypes=Backdrop&SortBy=Random&Limit=1"), &["Mixed"]),
        (sets("ImageTypes=Logo"), &[]),
        (sets("NameStartsWith=m"), &["Mixed"]),
        // Swiftfin's search for collections.
        ("/Items?Recursive=true&IncludeItemTypes=BoxSet,UserView&SearchTerm=mix".into(), &["Mixed"]),
        (sets("NameStartsWithOrGreater=n"), &[]),
        (sets("NameLessThan=m"), &[]),
    ];
    finds(&s, &token, &table).await;
    // Paged after it's filtered.
    let answer = s.get(&token, &titles("IsHd=true&Limit=1&StartIndex=1")).await;
    assert_eq!(names(answer["Items"].as_array().unwrap()), ["Severance"]);
    assert_eq!(answer["TotalRecordCount"], 2);

    // An episode's rating finds its season and show, but only when the
    // profile sees the episode.
    run(&s.db, "UPDATE works SET content_rating = NULL WHERE root_id = ?1", severance).await;
    run(&s.db, "UPDATE works SET content_rating = 'PG' WHERE id = ?1", first).await;
    let parents = ids(&[severance, season(&s.db, severance, 1).await]);
    let rated = |on| format!("/Items?Ids={parents}&HasOfficialRating={on}");
    finds(&s, &token, &[(rated(true), &["Severance", "Season 1"]), (rated(false), &[])]).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", first).await;
    limit(&s, &user, hiding("Gore")).await;
    finds(
        &s,
        &token,
        &[
            (rated(true), &[]),
            (rated(false), &["Severance", "Season 1"]),
            (titles("Is4K=true"), &[]),
            (episodes("MinWidth=3840"), &[]),
            (episodes("MinHeight=2160"), &[]),
            (titles("IsHd=true"), &["Bluey", "Severance"]),
            (titles("HasSubtitles=true"), &[]),
            (titles("HasSubtitles=false"), all),
            (episodes("ImageTypes=Primary"), &[]),
            // Its own limits, however old an app says.
            (episodes("MaxOfficialRating=18"), &["Magic Xylophone", "Half Loop", "In Perpetuity", "Main Title"]),
        ],
    )
    .await;
}

/// A playlist changed by an app is changed whole or not at all.
#[tokio::test]
async fn a_playlist_refused_a_name_keeps_its_entries() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={}", hex(severance))).await;
    made(&s, &token, "/Playlists?name=Taken").await;
    let change = async |body: Value| {
        s.send(Method::POST, &format!("/Playlists/{playlist}"), Some(body), Some(&token)).await.status()
    };
    let is = async |name: &str, holds: &[&str]| {
        let lists = s.items(&token, "/Items?Recursive=true&IncludeItemTypes=Playlist").await;
        assert!(names(&lists).contains(&name), "{:?}", names(&lists));
        assert_eq!(names(&s.items(&token, &format!("/Playlists/{playlist}/Items")).await), holds);
    };
    let long = "x".repeat(1000);
    for name in ["taken", " ", long.as_str()] {
        assert_eq!(change(json!({ "Name": name, "Ids": [hex(bluey)] })).await, StatusCode::BAD_REQUEST, "{name}");
        is("Mine", &["Severance"]).await;
    }
    assert_eq!(change(json!({ "Name": "Ours", "Ids": [hex(bluey), hex(severance)] })).await, StatusCode::NO_CONTENT);
    is("Ours", &["Bluey", "Severance"]).await;
    assert_eq!(change(json!({ "Name": "Mine" })).await, StatusCode::NO_CONTENT);
    is("Mine", &["Bluey", "Severance"]).await;
    // What its profile no longer sees stays in it, whatever else changes.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    assert_eq!(change(json!({ "Name": "taken", "Ids": [] })).await, StatusCode::BAD_REQUEST);
    is("Mine", &["Bluey"]).await;
    assert_eq!(change(json!({ "Name": "Ours", "Ids": [] })).await, StatusCode::NO_CONTENT);
    is("Ours", &[]).await;
    limit(&s, &user, limits::Limits::default()).await;
    is("Ours", &["Severance"]).await;
}

#[tokio::test]
async fn movie_filters_match_the_catalog_before_counting_and_paging() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let movies = films(&s, &[(90, "Alpha", 2025), (91, "Beta", 2026)]).await;
    for sql in [
        "UPDATE works SET summary = 'Plot', content_rating = 'PG', refresh_locked = 1 WHERE id = ?1",
        "INSERT INTO work_ids VALUES ('imdb','movie','tt1234567',?1), ('tmdb','movie','12345',?1)",
        "INSERT INTO credits (work_id, person_id, role, position, source)
         SELECT ?1, id, 'cast', 0, 'local' FROM people WHERE name = 'Adam Scott'",
        "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Private'), (?1, 'genre', 'Mystery'),
          (?1, 'tag', 'Sample')",
    ] {
        run(&s.db, sql, movies[1]).await;
    }
    for path in ["/Items".to_owned(), format!("/Users/{user}/Items")] {
        let movies = |q: &str| format!("{path}?Recursive=true&IncludeItemTypes=Movie&Limit=1&{q}");
        for key in ["HasOverview", "HasTmdbId", "HasImdbId", "HasOfficialRating", "IsLocked"] {
            finds(
                &s,
                &token,
                &[(movies(&format!("{key}=true")), &["Beta"]), (movies(&format!("{key}=false")), &["Alpha"])],
            )
            .await;
        }
        finds(
            &s,
            &token,
            &[
                (movies("Person=Adam%20Scott"), &["Beta"]),
                (movies("Person=Adam"), &[]),
                (movies("Person=adam%20scott"), &[]),
                (movies("Person=Unknown"), &[]),
                (movies("Tags=Sample"), &["Beta"]),
                (movies("Tags=Private"), &["Beta"]),
                (movies("Tags=Sam"), &[]),
                (movies("HasImdbId=true&HasOverview=false"), &[]),
                (movies("LocationTypes=Virtual"), &[]),
                (movies("LocationTypes=FileSystem,Virtual"), &[]),
                (movies("LocationTypes=FileSystem&IsLocked=true"), &["Beta"]),
            ],
        )
        .await;
    }
    let show = hex(work(&s.db, "show", "Severance").await);
    let missing = format!("/Items?ParentId={show}&Recursive=true&IncludeItemTypes=Episode&IsMissing=true");
    finds(
        &s,
        &token,
        &[
            (format!("{missing}&LocationTypes=Virtual"), &["The Grim Barbarity", "Hello, Ms. Cobel"]),
            (format!("{missing}&LocationTypes=FileSystem"), &[]),
        ],
    )
    .await;

    let parent = format!("ParentId={}&IncludeItemTypes=Movie", hex(s.library));
    for q in ["", "?IncludeItemTypes=Movie", "?MediaTypes=Video"] {
        let legacy = s.get(&token, &format!("/Items/Filters{q}")).await;
        assert_eq!(legacy, json!({"Genres":[],"Tags":[],"OfficialRatings":[],"Years":[]}));
    }
    let legacy = format!("/Items/Filters?{parent}");
    assert_eq!(s.get(&token, &legacy).await["Years"], json!([2025, 2026]));
    for q in ["IncludeItemTypes=Movie", &parent] {
        let filters = s.get(&token, &format!("/Items/Filters2?{q}")).await;
        assert_eq!(names(filters["Genres"].as_array().unwrap()), ["Mystery"]);
        assert_eq!(filters["Tags"], json!(["Private", "Sample"]));
    }
    let root = s.get(&token, "/Items/Filters2").await;
    assert_eq!(root["AudioLanguages"], json!([]));
    assert_eq!(root["SubtitleLanguages"], json!([]));
    assert!(names(root["Genres"].as_array().unwrap()).contains(&"Mystery"));

    let detail = s.get(&token, &format!("/Items/{}", hex(movies[1]))).await;
    assert_eq!(detail["Tags"], json!(["Sample"]));
    assert_eq!(detail["People"][0]["Name"], "Adam Scott");
    limit(&s, &user, hiding("Private")).await;
    assert_eq!(s.get(&token, &legacy).await["Years"], json!([2025]));
    let filters = s.get(&token, &format!("/Items/Filters2?{parent}")).await;
    assert_eq!(filters["Genres"], json!([]));
    assert_eq!(filters["Tags"], json!([]));
    for q in ["IsLocked=true", "Tags=Sample", "Person=Adam%20Scott", "HasOverview=true", "HasTmdbId=true"] {
        finds(&s, &token, &[(format!("/Users/{user}/Items?{parent}&{q}"), &[])]).await;
    }
    limit(&s, &user, limits::Limits { libraries: Some(vec![]), ..limits::Limits::default() }).await;
    assert_eq!(s.get(&token, &legacy).await["Years"], json!([]));
    for q in ["IncludeItemTypes=Movie", &parent] {
        let filters = s.get(&token, &format!("/Items/Filters2?{q}")).await;
        assert_eq!(filters["Genres"], json!([]));
        assert_eq!(filters["Tags"], json!([]));
    }
}

#[tokio::test]
async fn movie_and_artist_pages_report_the_signed_index_even_when_they_skip_nothing() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let movies = films(&s, &[(90, "Alpha", 2025), (91, "Beta", 2026)]).await;
    for path in ["/Items".to_owned(), format!("/Users/{user}/Items")] {
        let uri = format!("{path}?Recursive=true&IncludeItemTypes=Movie&Limit=1");
        for (start, expected) in [
            (i32::MIN, Some(movies[0])),
            (-1, Some(movies[0])),
            (0, Some(movies[0])),
            (1, Some(movies[1])),
            (9, None),
            (i32::MAX, None),
        ] {
            let page = s.get(&token, &format!("{uri}&StartIndex={start}")).await;
            assert_eq!(page["StartIndex"], start);
            assert_eq!(page["TotalRecordCount"], 2);
            let ids: Vec<_> =
                page["Items"].as_array().unwrap().iter().map(|item| item["Id"].as_str().unwrap()).collect();
            assert_eq!(ids, expected.map(hex).into_iter().collect::<Vec<_>>());
        }
    }
    for path in ["/Artists", "/Artists/AlbumArtists"] {
        for start in [-1, 0, 1, 9] {
            let page = s.get(&token, &format!("{path}?limit=1&startIndex={start}")).await;
            assert_eq!(page, json!({"Items":[],"TotalRecordCount":0,"StartIndex":start}));
        }
    }
}

#[tokio::test]
async fn list_options_omit_fields_and_count_the_requested_page_only_on_items() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let movies = films(&s, &[(90, "Alpha", 2025), (91, "Beta", 2026)]).await;
    crate::swiftfin::choose(&s.db, &s.blobs, movies[0], "poster", crate::swiftfin::jpeg(80, 120), 8123).await;
    for path in ["/Items".to_owned(), format!("/Users/{user}/Items")] {
        let uri = format!("{path}?Recursive=true&IncludeItemTypes=Movie&Limit=1");
        let page = s.get(&token, &uri).await;
        assert_eq!(page["TotalRecordCount"], 2);
        assert!(page["Items"][0]["ImageTags"]["Primary"].is_string());
        assert!(page["Items"][0]["UserData"].is_object());
        let disabled = format!("{uri}&EnableUserData=false&EnableImages=false&EnableTotalRecordCount=false");
        for (start, total) in [(0, 1), (1, 1), (2, 0)] {
            let page = s.get(&token, &format!("{disabled}&StartIndex={start}")).await;
            assert_eq!(page["StartIndex"], start);
            assert_eq!(page["TotalRecordCount"], total);
            assert_eq!(page["Items"].as_array().unwrap().len(), total);
            for row in page["Items"].as_array().unwrap() {
                for key in ["ImageTags", "BackdropImageTags", "PrimaryImageAspectRatio", "UserData"] {
                    assert!(row.get(key).is_none(), "{key}");
                }
            }
        }
        let page = s.get(&token, &format!("{disabled}&ImageTypes=Primary")).await;
        assert_eq!(page["Items"][0]["Name"], "Alpha");
        assert_eq!(page["TotalRecordCount"], 1);
    }
    let show = hex(work(&s.db, "show", "Severance").await);
    let uri = format!("/Shows/{show}/Episodes?Season=1&Limit=1&EnableUserData=false&EnableTotalRecordCount=false");
    let page = s.get(&token, &uri).await;
    assert_eq!(page["TotalRecordCount"], 3);
    assert_eq!(page["Items"].as_array().unwrap().len(), 1);
    assert!(page["Items"][0].get("UserData").is_none());
}

#[tokio::test]
async fn visible_lists_have_the_same_parent_in_the_root_their_detail_and_their_ancestors() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    for uri in ["/UserViews", "/Items", "/Library/MediaFolders"] {
        assert_eq!(names(&s.items(&token, uri).await), ["TV Shows"]);
    }
    let pair = films(&s, &[(90, "Alpha", 2001), (91, "Beta", 2002)]).await;
    box_set_of(&s, 77, &pair).await;
    let collection = made(&s, &token, &format!("/Collections?name=Pair&ids={}", ids(&pair))).await;
    let playlist = made(&s, &token, &format!("/Playlists?name=Mine&ids={}", ids(&pair))).await;
    let views = s.items(&token, "/UserViews").await;
    assert_eq!(names(&views), ["TV Shows", "Collections", "Box sets", "Playlists"]);
    for uri in ["/Items".to_owned(), format!("/Users/{user}/Items?Limit=1&StartIndex=1")] {
        assert_eq!(s.items(&token, &uri).await, views);
    }
    let folders = s.items(&token, "/Library/MediaFolders").await;
    assert_eq!(names(&folders), ["Box sets", "Collections", "Playlists", "TV Shows"]);
    assert!(s.items(&token, "/Library/MediaFolders?IsHidden=true").await.is_empty());
    let groups = s.get(&token, "/UserViews/GroupingOptions").await;
    assert_eq!(groups, json!([{"Name":"TV Shows","Id":hex(s.library)}]));
    for (id, view) in [collection, hex(Uuid::from_u128(77)), playlist].iter().zip(&views[1..]) {
        let detail = s.get(&token, &format!("/Items/{id}")).await;
        assert_eq!(detail["ParentId"], view["Id"]);
        assert_eq!(s.get(&token, &format!("/Items/{id}/Ancestors")).await, json!([view]));
        let parent = view["Id"].as_str().unwrap();
        assert_eq!(s.get(&token, &format!("/Items/{parent}/Ancestors")).await, json!([]));
        assert_eq!(s.items(&token, &format!("/Items?ParentId={parent}")).await[0]["Id"], *id);
    }
}

#[tokio::test]
async fn an_empty_collection_uses_the_only_library_and_keeps_the_app_that_made_it() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let id = made(&s, &token, "/Collections?name=Weekend").await;
    let collection = s.catalog.collection(Uuid::parse_str(&id).unwrap()).await.unwrap().unwrap();
    assert_eq!(collection.library, s.library);
    assert!(collection.kept_by.is_some());
    assert_eq!(collection.kept_by_name.as_deref(), Some("Swiftfin tvOS"));
    let contents = format!("/Items?ParentId={id}");
    let title = hex(work(&s.db, "show", "Bluey").await);
    let edit = format!("/Collections/{id}/Items?ids={title}");
    let holding = format!("/Items/{title}/Collections");
    assert!(s.items(&token, &contents).await.is_empty());
    assert_eq!(s.send(Method::POST, &edit, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(names(&s.items(&token, &contents).await), ["Bluey"]);
    assert_eq!(s.items(&token, &holding).await[0]["Id"], id);
    assert_eq!(s.send(Method::DELETE, &edit, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    assert!(s.items(&token, &contents).await.is_empty());
    assert!(s.items(&token, &holding).await.is_empty());
}

#[tokio::test]
async fn a_supplied_parent_or_title_cannot_trigger_automatic_library_selection() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    for query in [
        "ParentId=",
        "parentId=invalid",
        "ids=",
        "Ids=invalid",
        "ids=,%20%7C",
        "ids=&Ids=invalid",
        &format!("parentId={}", hex(Uuid::nil())),
        &format!("ids={}", hex(Uuid::nil())),
    ] {
        let uri = format!("/Collections?name=Wrong&{query}");
        assert_eq!(s.send(Method::POST, &uri, None, Some(&token)).await.status(), StatusCode::BAD_REQUEST, "{query}");
    }
    assert!(s.items(&token, "/Items?IncludeItemTypes=BoxSet").await.is_empty());
    assert!(s.catalog.remove_library(s.library, &|_, _| catalog::Named::default()).await.unwrap());
    let response = s.send(Method::POST, "/Collections?name=Missing", None, Some(&token)).await;
    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_bad_explicit_collection_parent_never_falls_back_to_the_first_title() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let title = hex(work(&s.db, "show", "Bluey").await);
    for parent in ["invalid", &hex(Uuid::nil()), &title] {
        let uri = format!("/Collections?name=Wrong&parentId={parent}&ids={title}");
        assert_eq!(s.send(Method::POST, &uri, None, Some(&token)).await.status(), StatusCode::BAD_REQUEST);
    }
    assert!(s.items(&token, "/Items?IncludeItemTypes=BoxSet").await.is_empty());
    let id = made(&s, &token, &format!("/Collections?name=Mine&parentId={}", hex(s.library))).await;
    let add = format!("/Collections/{id}/Items?ids={title}");
    assert_eq!(s.send(Method::POST, &add, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(names(&s.items(&token, &format!("/Items?ParentId={id}")).await), ["Bluey"]);
}

#[tokio::test]
async fn a_playlist_move_and_removal_address_one_occurrence_of_a_repeated_title() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let pair = films(&s, &[(90, "Alpha", 2001), (91, "Beta", 2002)]).await;
    let id = made(&s, &token, &format!("/Playlists?name=Mine&ids={}", ids(&pair))).await;
    let list = format!("/Playlists/{id}");
    let (a, b) = (hex(pair[0]), hex(pair[1]));
    let edit = json!({"Name":"Renamed","Ids":[b,a,b]});
    assert_eq!(s.send(Method::POST, &list, Some(edit), Some(&token)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.get(&token, &format!("/Items/{id}")).await["Name"], "Renamed");
    let uri = format!("{list}/Items");
    let entries = s.items(&token, &uri).await;
    assert_eq!(names(&entries), ["Beta", "Alpha", "Beta"]);
    let last = entries[2]["PlaylistItemId"].as_str().unwrap();
    assert_ne!(entries[0]["PlaylistItemId"], last);
    let move_last = format!("{uri}/{last}/Move/0");
    assert_eq!(s.send(Method::POST, &move_last, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    let moved = s.items(&token, &uri).await;
    assert_eq!(moved[0], entries[2]);
    assert_eq!(moved[1..], entries[..2]);
    let remove = format!("{uri}?entryIds={last}");
    assert_eq!(s.send(Method::DELETE, &remove, None, Some(&token)).await.status(), StatusCode::NO_CONTENT);
    assert_eq!(s.items(&token, &uri).await, entries[..2]);
}

#[tokio::test]
async fn a_member_sees_public_tags_without_learning_labels_or_opening_hidden_libraries() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let movies = films(&s, &[(90, "Alpha", 2025), (91, "Beta", 2026)]).await;
    run(
        &s.db,
        "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'tag', 'Public'), (?1, 'label', 'Private')",
        movies[0],
    )
    .await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Public')", movies[1]).await;
    let filters = "/Items/Filters2?IncludeItemTypes=Movie";
    assert_eq!(s.get(&token, filters).await["Tags"], json!(["Private", "Public"]));
    let member = crate::swiftfin::member(&s, 901, hiding("Public")).await;
    run(&s.db, "UPDATE jellyfin_tokens SET profile_id = ?1", member).await;
    let member_path = format!("/Users/{}/Items", hex(member));
    for path in ["/Items", &member_path] {
        let query = |tag: &str| format!("{path}?Recursive=true&IncludeItemTypes=Movie&Fields=Tags&Tags={tag}");
        finds(&s, &token, &[(query("Private"), &[]), (query("Public"), &["Alpha"])]).await;
        assert_eq!(s.get(&token, &query("Public")).await["Items"][0]["Tags"], json!(["Public"]));
    }
    assert_eq!(s.get(&token, filters).await["Tags"], json!(["Public"]));
    s.limits.set(member, limits::Limits { libraries: Some(vec![]), ..limits::Limits::default() }).await.unwrap();
    assert_eq!(s.get(&token, filters).await["Tags"], json!([]));
    finds(&s, &token, &[("/Items?Recursive=true&IncludeItemTypes=Movie&Tags=Public".into(), &[])]).await;
}

#[tokio::test]
async fn one_public_tag_finds_every_spelling_without_expanding_a_private_label() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let movies = films(&s, &[(90, "Alpha", 2025), (91, "Beta", 2026), (92, "Gamma", 2026)]).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'tag', 'École')", movies[0]).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'tag', 'école')", movies[1]).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'école')", movies[2]).await;
    let filters = s.get(&token, "/Items/Filters2?IncludeItemTypes=Movie").await;
    assert_eq!(filters["Tags"], json!(["école"]));
    for path in ["/Items".to_owned(), format!("/Users/{user}/Items")] {
        let query = |tag: &str| format!("{path}?Recursive=true&IncludeItemTypes=Movie&Tags={tag}");
        finds(
            &s,
            &token,
            &[(query("%C3%89cole"), &["Alpha", "Beta"]), (query("%C3%A9cole"), &["Alpha", "Beta", "Gamma"])],
        )
        .await;
    }
}
