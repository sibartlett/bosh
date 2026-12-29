//! The orders `/Items` lists in, as Jellyfin 12 sorts: each of `SortBy`'s
//! sorts in turn, then by name, whether it lists a library, titles by
//! `Ids`, or collections, box sets and playlists themselves; and tracks and
//! subtitle files found by their language (specs/jellyfin.md#browsing).

#![allow(clippy::unwrap_used)]

use axum::http::Method;
use serde_json::json;
use uuid::Uuid;

use crate::list_queries::{films, finds, ids, made};
use crate::swiftfin::{Server, box_set_of, film, hex, hiding, limit, names, run, season, server, work};

#[tokio::test]
async fn collections_box_sets_and_playlists_are_sorted_as_asked() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let films = films(&s, &[(90, "Alpha", 2001), (91, "Beta", 2002)]).await;
    let holds = ids(&films);
    for uri in ["/Collections?name=The%20Zoo", "/Collections?name=Attic", "/Playlists?name=Yard", "/Playlists?name=Bag"]
    {
        made(&s, &token, &format!("{uri}&ids={holds}")).await;
    }
    box_set_of(&s, 77, &films).await;
    // When each was made: the box set first, then as they're named here.
    for sql in [
        "UPDATE collections SET created = 5000 WHERE title = 'The Zoo' AND ?1 IS NOT NULL",
        "UPDATE collections SET created = 3000 WHERE title = 'Attic' AND ?1 IS NOT NULL",
        "UPDATE playlists SET created = 4000 WHERE title = 'Yard' AND ?1 IS NOT NULL",
        "UPDATE playlists SET created = 5000 WHERE title = 'Bag' AND ?1 IS NOT NULL",
    ] {
        run(&s.db, sql, s.library).await;
    }
    let of = |types: &str, asked: &str| format!("/Items?Recursive=true&IncludeItemTypes={types}&{asked}");
    let both = |asked: &str| of("BoxSet,Playlist", asked);
    let unasked = &["Attic", "The Zoo", "The Films", "Bag", "Yard"][..];
    let by_name = &["Attic", "Bag", "The Films", "Yard", "The Zoo"][..];
    let table: Vec<(String, &[&str])> = vec![
        (both(""), unasked),
        (both("SortBy=Default"), unasked),
        // By name whatever they are, "The Zoo" under Z.
        (both("SortBy=SortName"), by_name),
        (both("SortBy=SortName&SortOrder=Descending"), &["The Zoo", "Yard", "The Films", "Bag", "Attic"]),
        (both("SortBy=DateCreated"), &["The Films", "Attic", "Yard", "Bag", "The Zoo"]),
        // Made together, by name, whichever way.
        (both("SortBy=DateCreated&SortOrder=Descending"), &["Bag", "The Zoo", "Yard", "Attic", "The Films"]),
        (both("SortBy=DateCreated,SortName&SortOrder=Descending"), &["The Zoo", "Bag", "Yard", "Attic", "The Films"]),
        // None has a year: by name.
        (both("SortBy=ProductionYear&SortOrder=Descending"), by_name),
        // Nor is there such a sort.
        (both("SortBy=VideoBitRate"), by_name),
        (of("BoxSet", "SortBy=SortName&SortOrder=Descending"), &["The Zoo", "The Films", "Attic"]),
        (of("Playlist", "SortBy=SortName"), &["Bag", "Yard"]),
        (
            format!("/Items?ParentId={}&IncludeItemTypes=BoxSet&SortBy=SortName&SortOrder=Descending", hex(s.library)),
            &["The Zoo", "Attic"],
        ),
    ];
    finds(&s, &token, &table).await;
    let page = s.items(&token, &both("SortBy=SortName&StartIndex=1&Limit=2")).await;
    assert_eq!(names(&page), ["Bag", "The Films"]);
    // The views themselves too.
    let views = s.items(&token, "/UserViews").await;
    let view = |name: &str| views.iter().find(|v| v["Name"] == name).unwrap()["Id"].as_str().unwrap();
    for (name, found) in [("Collections", &["The Zoo", "Attic"][..]), ("Playlists", &["Yard", "Bag"])] {
        let uri = format!("/Items?ParentId={}&SortBy=SortName&SortOrder=Descending", view(name));
        assert_eq!(names(&s.items(&token, &uri).await), found, "{name}");
    }

    // Shuffled, each is there once over the pages.
    let mut shuffles = Vec::new();
    for _ in 0..12 {
        let mut all = Vec::new();
        for start in [0, 2, 4] {
            let page = s.get(&token, &both(&format!("SortBy=Random&Limit=2&StartIndex={start}"))).await;
            assert_eq!(page["TotalRecordCount"], 5);
            all.extend(names(page["Items"].as_array().unwrap()).into_iter().map(str::to_owned));
        }
        shuffles.push(all.clone());
        all.sort();
        assert_eq!(all, ["Attic", "Bag", "The Films", "The Zoo", "Yard"]);
    }
    assert!(shuffles.iter().any(|s| *s != shuffles[0]), "shuffled anew: {shuffles:?}");

    // One the profile sees nothing of is in no order.
    for film in films {
        run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", film).await;
    }
    limit(&s, &user, hiding("Gore")).await;
    finds(&s, &token, &[(both("SortBy=SortName"), &["Bag", "Yard"])]).await;
}

#[tokio::test]
async fn a_library_is_sorted_by_each_sort_in_turn() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let films = films(&s, &[(90, "Delta", 2001), (91, "Beta", 2001), (92, "Gamma", 2002), (93, "Alpha", 2002)]).await;
    for (film, sql) in [
        (films[0], "UPDATE works SET audience_rating = 7.5 WHERE id = ?1"),
        (films[1], "UPDATE works SET audience_rating = 6.5 WHERE id = ?1"),
        (films[2], "UPDATE works SET audience_rating = 7.5 WHERE id = ?1"),
    ] {
        run(&s.db, sql, film).await;
    }
    for film in [films[1], films[3]] {
        s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(film)), None, Some(&token)).await;
    }
    let of = |asked: &str| format!("/Items?Recursive=true&IncludeItemTypes=Movie&{asked}");
    let table: Vec<(String, &[&str])> = vec![
        (of("SortBy=ProductionYear,SortName&SortOrder=Descending"), &["Gamma", "Alpha", "Delta", "Beta"]),
        (of("SortBy=ProductionYear,SortName&SortOrder=Descending,Ascending"), &["Alpha", "Gamma", "Beta", "Delta"]),
        (of("SortBy=ProductionYear,CommunityRating"), &["Beta", "Delta", "Alpha", "Gamma"]),
        (
            of("SortBy=ProductionYear,CommunityRating&SortOrder=Ascending,Descending"),
            &["Delta", "Beta", "Gamma", "Alpha"],
        ),
        (
            of("SortBy=CommunityRating,ProductionYear,SortName&SortOrder=Descending"),
            &["Gamma", "Delta", "Beta", "Alpha"],
        ),
        // One Bosh has nothing for is skipped, wherever it is.
        (of("SortBy=VideoBitRate,ProductionYear&SortOrder=Descending"), &["Alpha", "Gamma", "Beta", "Delta"]),
        (of("SortBy=Default,ProductionYear"), &["Beta", "Delta", "Alpha", "Gamma"]),
        (of("SortBy=VideoBitRate&SortOrder=Descending"), &["Gamma", "Delta", "Beta", "Alpha"]),
    ];
    finds(&s, &token, &table).await;
    // Each part shuffled: favorites are still first.
    let found = s.items(&token, &of("SortBy=IsFavoriteOrLiked,Random&SortOrder=Descending")).await;
    let liked: Vec<bool> = found.iter().map(|i| i["UserData"]["IsFavorite"].as_bool().unwrap()).collect();
    assert_eq!(liked, [true, true, false, false]);
}

/// Whatever is asked, a library's pages follow on from each other, each
/// title once, in the order a collection of the same films in name order
/// is sorted: the two sort in different places.
#[tokio::test]
async fn a_librarys_pages_follow_on_whatever_the_sorts() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    // Many alike by each, two of them by name too.
    let mut held = Vec::new();
    for n in 0..20_u128 {
        let title = format!("Film {:02}", (n * 7 % 20).max(1));
        held.push((title.clone(), film(&s, 100 + n, &title, 2000 + i64::try_from(n % 3).unwrap()).await));
    }
    for (n, (_, film)) in held.iter().enumerate() {
        if n % 4 != 0 {
            let rated = [
                "UPDATE works SET audience_rating = 6.5, min_age = 12 WHERE id = ?1",
                "UPDATE works SET audience_rating = 8, min_age = 7 WHERE id = ?1",
            ];
            run(&s.db, rated[n / 2 % 2], *film).await;
        }
        if n % 5 == 0 {
            s.send(Method::POST, &format!("/UserPlayedItems/{}", hex(*film)), None, Some(&token)).await;
        }
    }
    held.sort();
    let films: Vec<Uuid> = held.into_iter().map(|(_, film)| film).collect();
    let collection = made(&s, &token, &format!("/Collections?name=Films&ids={}", ids(&films))).await;
    let sorts = ["SortName", "ProductionYear", "CommunityRating", "OfficialRating", "IsPlayed"];
    let orders = ["Ascending", "Descending", "Ascending,Descending", "Descending,Ascending"];
    let mut asked = vec!["SortBy=IsPlayed,ProductionYear,OfficialRating,SortName&SortOrder=Descending".to_owned()];
    for (a, first) in sorts.iter().enumerate() {
        for (b, second) in sorts.iter().enumerate().filter(|(b, _)| *b != a) {
            asked.push(format!("SortBy={first},{second}&SortOrder={}", orders[(a + b) % orders.len()]));
        }
    }
    let listed = async |uri: &str| -> Vec<String> {
        s.items(&token, uri).await.iter().map(|i| i["Id"].as_str().unwrap().to_owned()).collect()
    };
    for asked in asked {
        let whole = listed(&format!("/Items?ParentId={collection}&{asked}")).await;
        assert_eq!(whole.len(), 20);
        let mut pages = Vec::new();
        for start in [0, 8, 16] {
            let uri = format!("/Items?Recursive=true&IncludeItemTypes=Movie&{asked}&StartIndex={start}&Limit=8");
            pages.extend(listed(&uri).await);
        }
        assert_eq!(pages, whole, "{asked}");
        let named = listed(&format!("/Items?Ids={}&{asked}", ids(&films))).await;
        assert_eq!(named, whole, "by Ids, {asked}");
    }
}

#[tokio::test]
async fn seasons_are_sorted_by_the_watching_of_their_episodes() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    // Severance's special is watched, one of its first season's three
    // begun; then all of Bluey's only season, twice.
    let (half, xylophone) =
        (work(&s.db, "episode", "Half Loop").await, work(&s.db, "episode", "Magic Xylophone").await);
    s.play(&token, &user, work(&s.db, "episode", "Main Title").await, 1_490_000).await;
    for _ in 0..2 {
        s.play(&token, &user, xylophone, 1_490_000).await;
    }
    s.play(&token, &user, half, 330_000).await;
    let collection = made(&s, &token, &format!("/Collections?name=Mixed&ids={}", ids(&[bluey, severance]))).await;
    let seasons = [season(&s.db, severance, 1).await, season(&s.db, bluey, 1).await, season(&s.db, severance, 0).await];
    let series = |items: &[serde_json::Value]| -> Vec<String> {
        items.iter().map(|i| format!("{} {}", i["SeriesName"].as_str().unwrap(), i["IndexNumber"])).collect()
    };
    let sorted = async |sort: &str, order: &[&str]| {
        for from in [
            "Recursive=true&".to_owned(),
            format!("ParentId={collection}&Recursive=true&"),
            format!("Ids={}&", ids(&seasons)),
        ] {
            let uri = format!("/Items?{from}IncludeItemTypes=Season&{sort}");
            assert_eq!(series(&s.items(&token, &uri).await), order, "{uri}");
        }
    };
    sorted("SortBy=DatePlayed&SortOrder=Descending", &["Severance 1", "Bluey 1", "Severance 0"]).await;
    sorted("SortBy=PlayCount&SortOrder=Descending", &["Bluey 1", "Severance 0", "Severance 1"]).await;
    sorted("SortBy=IsPlayed,PlayCount", &["Severance 1", "Severance 0", "Bluey 1"]).await;

    // The nearest to a search first, though Bluey is before Severance, and
    // an episode by its sort name, listed with seasons or not.
    run(&s.db, "UPDATE works SET title = 'Season 12' WHERE id = ?1", seasons[1]).await;
    sorted("SearchTerm=season%201", &["Severance 1", "Bluey 1"]).await;
    run(&s.db, "UPDATE works SET title = 'The Pilot', sort_title = 'pilot' WHERE id = ?1", half).await;
    run(&s.db, "UPDATE works SET title = 'Pilot Two', sort_title = 'pilot two' WHERE id = ?1", xylophone).await;
    for types in ["Episode", "Episode,Season"] {
        for from in [String::new(), format!("&ParentId={collection}")] {
            let uri = format!("/Items?Recursive=true&IncludeItemTypes={types}&SearchTerm=pilot{from}");
            finds(&s, &token, &[(uri, &["The Pilot", "Pilot Two"])]).await;
        }
    }
    // A show by its original title, asked for with seasons or not.
    run(&s.db, "UPDATE works SET original_title = 'Blue' WHERE id = ?1", severance).await;
    for types in ["Series", "Series,Season"] {
        let uri = format!("/Items?Recursive=true&IncludeItemTypes={types}&SearchTerm=blue");
        finds(&s, &token, &[(uri, &["Severance", "Bluey"])]).await;
    }
    // A season by its sort name too, in a collection.
    run(&s.db, "UPDATE works SET title = 'The Pilot Season' WHERE id = ?1", seasons[1]).await;
    run(&s.db, "UPDATE works SET title = 'Pilot Season Recap', sort_title = 'pilot season recap' WHERE id = ?1", half)
        .await;
    let uri = format!(
        "/Items?ParentId={collection}&Recursive=true&IncludeItemTypes=Episode,Season&SearchTerm=pilot%20season"
    );
    finds(&s, &token, &[(uri, &["The Pilot Season", "Pilot Season Recap"])]).await;

    // Not by an episode the profile doesn't see.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", half).await;
    limit(&s, &user, hiding("Gore")).await;
    sorted("SortBy=DatePlayed&SortOrder=Descending", &["Bluey 1", "Severance 0", "Severance 1"]).await;
}

#[tokio::test]
async fn titles_asked_for_by_id_are_sorted_by_every_sort() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let films = films(&s, &[(90, "Alpha", 2001), (91, "Beta", 2001), (92, "Gamma", 2002)]).await;
    for (film, sql) in [
        (films[0], "UPDATE works SET critic_rating = 5.0, min_age = 18 WHERE id = ?1"),
        (films[1], "UPDATE works SET critic_rating = 9.0, min_age = 7 WHERE id = ?1"),
        (films[2], "UPDATE works SET critic_rating = 7.0, min_age = 12 WHERE id = ?1"),
        (films[0], "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'Netflix')"),
        (films[1], "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'Universal')"),
        (films[2], "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'A24')"),
    ] {
        run(&s.db, sql, film).await;
    }
    s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(films[2])), None, Some(&token)).await;
    let of = |asked: &str| format!("/Items?Ids={}&{asked}", ids(&[films[1], films[0], films[2]]));
    let table: Vec<(String, &[&str])> = vec![
        (of(""), &["Beta", "Alpha", "Gamma"]),
        (of("SortBy=CriticRating"), &["Alpha", "Gamma", "Beta"]),
        (of("SortBy=CriticRating&SortOrder=Descending"), &["Beta", "Gamma", "Alpha"]),
        (of("SortBy=OfficialRating"), &["Beta", "Gamma", "Alpha"]),
        (of("SortBy=Studio"), &["Gamma", "Alpha", "Beta"]),
        (of("SortBy=IsFavoriteOrLiked&SortOrder=Descending"), &["Gamma", "Alpha", "Beta"]),
        (of("SortBy=ProductionYear,CriticRating&SortOrder=Descending"), &["Gamma", "Beta", "Alpha"]),
        // None has a place in a show.
        (of("SortBy=IndexNumber,CriticRating"), &["Alpha", "Gamma", "Beta"]),
    ];
    finds(&s, &token, &table).await;
    // Shuffled, the pages after one shown leave none of the rest out, also
    // of those the catalog keeps.
    for film in &films {
        run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'genre', 'Drama')", *film).await;
    }
    let mut shown: Vec<String> = Vec::new();
    for start in 0..3 {
        let uri =
            of(&format!("Genres=Drama&SortBy=Random&Limit=1&StartIndex={start}&ExcludeItemIds={}", shown.join(",")));
        let page = s.items(&token, &uri).await;
        assert_eq!(page.len(), 1, "{uri}");
        shown.push(page[0]["Id"].as_str().unwrap().to_owned());
    }
    shown.sort();
    shown.dedup();
    assert_eq!(shown.len(), 3);
    // An episode that isn't here has a place among those that are, its age
    // rating and studio its show's.
    let show = work(&s.db, "show", "Severance").await;
    run(&s.db, "UPDATE works SET min_age = 15 WHERE root_id = ?1", show).await;
    run(&s.db, "DELETE FROM work_tags WHERE work_id = ?1 AND kind = 'studio'", show).await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'studio', 'Endeavor')", show).await;
    let (gone, half) = (work(&s.db, "episode", "The Grim Barbarity").await, work(&s.db, "episode", "Half Loop").await);
    run(&s.db, "UPDATE works SET runtime = 5400000 WHERE id = ?1", gone).await;
    let of = |asked: &str| format!("/Items?Ids={}&{asked}", ids(&[half, gone, films[0]]));
    let table: Vec<(String, &[&str])> = vec![
        (of("SortBy=PremiereDate&SortOrder=Descending"), &["The Grim Barbarity", "Half Loop", "Alpha"]),
        (of("SortBy=PlayCount,PremiereDate"), &["Alpha", "Half Loop", "The Grim Barbarity"]),
        (of("SortBy=OfficialRating,PremiereDate"), &["Half Loop", "The Grim Barbarity", "Alpha"]),
        (of("SortBy=Runtime&SortOrder=Descending"), &["The Grim Barbarity", "Half Loop", "Alpha"]),
        (of("SortBy=Studio,PremiereDate"), &["Half Loop", "The Grim Barbarity", "Alpha"]),
        (
            of("SortBy=IsPlayed,DateCreated,PremiereDate&SortOrder=Descending").replace(&hex(films[0]), ""),
            &["Half Loop", "The Grim Barbarity"],
        ),
    ];
    finds(&s, &token, &table).await;
    // Specials first by number, in the show, by id and in the library alike.
    let special = work(&s.db, "episode", "Main Title").await;
    let from = [
        format!("ParentId={}&Recursive=true", hex(show)),
        format!("Ids={}", ids(&[half, special])),
        "Recursive=true".to_owned(),
    ];
    for from in from {
        for sort in ["ParentIndexNumber,IndexNumber", "AiredEpisodeOrder"] {
            let uri = format!("/Items?{from}&IncludeItemTypes=Episode&SortBy={sort}");
            assert_eq!(names(&s.items(&token, &uri).await)[0], "Main Title", "{uri}");
        }
    }
    // A season without a date has its first episode's, as its item says.
    run(&s.db, "UPDATE works SET date = NULL, year = NULL WHERE root_id = ?1 AND kind = 'season'", show).await;
    for (order, first) in [("Ascending", "Specials"), ("Descending", "Season 1")] {
        let uri = format!("/Items?ParentId={}&SortBy=PremiereDate&SortOrder={order}", hex(show));
        let seasons = s.items(&token, &uri).await;
        let dates: Vec<&str> = seasons.iter().map(|i| i["PremiereDate"].as_str().unwrap()).collect();
        assert_eq!(names(&seasons)[0], first, "{dates:?}");
        assert_eq!(dates.is_sorted(), order == "Ascending", "{dates:?}");
    }
}

#[tokio::test]
async fn subtitle_files_are_found_by_their_language() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    // French is only in the file beside Severance's first episode, named
    // `fr`; apps ask with the three letters a file's own tracks have.
    run(&s.db, "DELETE FROM file_tracks WHERE kind = 'subtitle' AND language = 'fre' AND ?1 IS NOT NULL", first).await;
    let of = |types: &str, asked: &str| format!("/Items?Recursive=true&IncludeItemTypes={types}&{asked}");
    let table: Vec<(String, &[&str])> = vec![
        (of("Series", "SubtitleLanguages=fre"), &["Severance"]),
        (of("Episode", "SubtitleLanguages=fre"), &["Good News About Hell"]),
        (of("Episode", "SubtitleLanguages=fra"), &["Good News About Hell"]),
        (of("Episode", "SubtitleLanguages=fr"), &["Good News About Hell"]),
        (of("Episode", "SubtitleLanguages=ger"), &[]),
        (of("Episode", "AudioLanguages=fre"), &[]),
    ];
    finds(&s, &token, &table).await;
    let filters = s.get(&token, "/Items/Filters2?IncludeItemTypes=Series").await;
    assert_eq!(names(filters["SubtitleLanguages"].as_array().unwrap()), ["English", "French"]);
    // By its language, whatever its region; one its name gives none for by none.
    for (language, sql) in [
        ("por", r#"UPDATE files SET sidecars = replace(sidecars, '"fr"', '"pt-BR"') WHERE ?1 IS NOT NULL"#),
        ("", r#"UPDATE files SET sidecars = replace(sidecars, '"pt-BR"', 'null') WHERE ?1 IS NOT NULL"#),
    ] {
        run(&s.db, sql, first).await;
        for (asked, is) in
            [("por", true), ("pt-BR", true), ("por-br", true), ("pt_BR", true), ("pt-PT", false), ("p", false)]
        {
            let found = s.items(&token, &of("Episode", &format!("SubtitleLanguages={asked}"))).await;
            assert_eq!(found.len(), usize::from(is && !language.is_empty()), "{asked}, {language}");
        }
        let filters = s.get(&token, "/Items/Filters2?IncludeItemTypes=Series").await;
        let last = filters["SubtitleLanguages"].as_array().unwrap().last().unwrap()["Value"].clone();
        assert_eq!(last, if language.is_empty() { "eng" } else { language });
    }
    run(
        &s.db,
        r#"UPDATE files SET sidecars = replace(sidecars, '"language":null', '"language":"fr"') WHERE ?1 IS NOT NULL"#,
        first,
    )
    .await;

    // Not by one beside an episode the profile doesn't see.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", first).await;
    limit(&s, &user, hiding("Gore")).await;
    finds(&s, &token, &[(of("Series", "SubtitleLanguages=fre"), &[])]).await;
    let filters = s.get(&token, "/Items/Filters2?IncludeItemTypes=Series").await;
    assert_eq!(filters["SubtitleLanguages"].as_array().unwrap().len(), 1);
}

/// Gives `work`'s file one more track, of `kind` and `language`, in place of
/// the last given.
async fn tag_track(s: &Server, work: Uuid, kind: &str, language: &str) {
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("DELETE FROM file_tracks WHERE stream = 9").execute(&mut *tx).await.unwrap();
    let sql = "INSERT INTO file_tracks (file_id, stream, kind, language)
               SELECT cp.file_id, 9, ?2, ?3 FROM copy_parts cp JOIN copies c ON c.id = cp.copy_id WHERE c.work_id = ?1";
    sqlx::query(sql).bind(work).bind(kind).bind(language).execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
}

#[tokio::test]
async fn undetermined_audio_is_listed_and_selected_only_for_visible_tracks() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    // Keep the tagged track too. An untagged subtitle must not supply an audio match.
    run(
        &s.db,
        "INSERT INTO file_tracks (file_id, stream, kind)
         SELECT id, 9, CASE WHEN id IN (
             SELECT cp.file_id FROM copy_parts cp JOIN copies c ON c.id = cp.copy_id WHERE c.work_id = ?1
         ) THEN 'audio' ELSE 'subtitle' END FROM files",
        first,
    )
    .await;
    for kind in ["Episode", "Series"] {
        let query = format!("ParentId={}&IncludeItemTypes={kind}", hex(s.library));
        let filters = s.get(&token, &format!("/Items/Filters2?{query}")).await;
        let audio = filters["AudioLanguages"].as_array().unwrap();
        assert_eq!(
            audio,
            &[json!({"Name":"English","Value":"eng"}), json!({"Name":"Undetermined (und)","Value":"und"}),]
        );
        let code = audio[1]["Value"].as_str().unwrap();
        let title = if kind == "Episode" { "Good News About Hell" } else { "Severance" };
        finds(&s, &token, &[(format!("/Items?Recursive=true&{query}&AudioLanguages={code}"), &[title])]).await;
    }
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Private')", first).await;
    limit(&s, &user, hiding("Private")).await;
    for kind in ["Episode", "Series"] {
        let query = format!("IncludeItemTypes={kind}");
        let filters = s.get(&token, &format!("/Items/Filters2?{query}")).await;
        assert_eq!(filters["AudioLanguages"], json!([{"Name":"English","Value":"eng"}]));
        finds(&s, &token, &[(format!("/Items?Recursive=true&{query}&AudioLanguages=und"), &[])]).await;
    }
}

#[tokio::test]
async fn tracks_are_found_by_any_code_of_their_language() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let first = work(&s.db, "episode", "Good News About Hell").await;
    // No files beside the videos: what's found is in them.
    run(&s.db, "UPDATE files SET sidecars = '[]' WHERE ?1 IS NOT NULL", first).await;
    run(&s.db, "DELETE FROM file_tracks WHERE language IN ('fre', 'fra') AND ?1 IS NOT NULL", first).await;
    let of = |types: &str, asked: &str| format!("/Items?Recursive=true&IncludeItemTypes={types}&{asked}");
    for (kind, parameter) in [("audio", "AudioLanguages"), ("subtitle", "SubtitleLanguages")] {
        // As the track is tagged, how the language is listed, and whether it's found.
        for (tag, listed, asked) in [
            ("fre", "fre", [("fr", true), ("fre", true), ("FRA", true), ("fr-CA", false), ("ger", false)]),
            ("fr", "fre", [("fr", true), ("fre", true), ("fra", true), ("fr-CA", false), ("ger", false)]),
            ("pt-BR", "por", [("por", true), ("pt", true), ("pt-BR", true), ("por-br", true), ("pt-PT", false)]),
            ("por-BR", "por", [("por", true), ("pt", true), ("pt-BR", true), ("por-br", true), ("p", false)]),
            // As some taggers join a region.
            ("pt_BR", "por", [("por", true), ("pt_BR", true), ("pt-BR", true), ("por-br", true), ("pt-PT", false)]),
            // As downloaders tag Brazil's.
            ("pob", "por", [("por", true), ("pt-BR", true), ("pb", true), ("pob", true), ("pt-PT", false)]),
            // By a code withdrawn since, and the one it became.
            ("iw", "heb", [("he", true), ("heb", true), ("iw", true), ("he-IL", false), ("yi", false)]),
            ("in-ID", "ind", [("id", true), ("ind", true), ("id-ID", true), ("ms", false), ("it", false)]),
            ("mol", "rum", [("ro", true), ("rum", true), ("ron", true), ("mo", true), ("scr", false)]),
            ("srp", "srp", [("scc", true), ("sr", true), ("srp", true), ("scr", false), ("hr", false)]),
            // One Jellyfin's list doesn't have, and one not known, as it is.
            ("kj", "kua", [("kj", true), ("kua", true), ("kj-NA", false), ("kur", false), ("k", false)]),
            (
                "yue-Hant",
                "yue",
                [("yue", true), ("yue-Hant", true), ("YUE", true), ("yue-Hans", false), ("cmn", false)],
            ),
            // By the group's code too, which one of the group's doesn't find.
            ("cmn-Hans", "cmn", [("zho", true), ("chi", true), ("zh-Hans", true), ("cmn", true), ("zh-Hant", false)]),
            ("nb", "nob", [("nor", true), ("no", true), ("nob", true), ("nno", false), ("dan", false)]),
            ("nno", "nno", [("nor", true), ("NO", true), ("nn", true), ("nb", false), ("swe", false)]),
            ("nor", "nor", [("nor", true), ("no", true), ("nob", false), ("nn", false), ("nb-NO", false)]),
            // With its group's code before it.
            ("zh-yue", "yue", [("yue", true), ("zh", true), ("chi-yue", true), ("cmn", false), ("yue-HK", false)]),
            ("zho_yue_HK", "yue", [("yue", true), ("chi", true), ("yue-HK", true), ("zh-yue", true), ("nan", false)]),
            ("no-nob", "nob", [("nb", true), ("nor", true), ("no-nb", true), ("nno", false), ("nb-NO", false)]),
            ("zh-min-nan-TW", "nan", [("nan", true), ("zh", true), ("zh-nan", true), ("hak", false), ("yue", false)]),
        ] {
            tag_track(&s, first, kind, tag).await;
            for (code, is) in asked {
                for (types, title) in [("Series", "Severance"), ("Episode", "Good News About Hell")] {
                    let found: &[&str] = if is { &[title] } else { &[] };
                    finds(&s, &token, &[(of(types, &format!("{parameter}={code}")), found)]).await;
                }
            }
            // Listed once, however its tracks have it, by a code that finds it.
            let filters = s.get(&token, "/Items/Filters2?IncludeItemTypes=Series").await;
            let values: Vec<&str> =
                filters[parameter].as_array().unwrap().iter().map(|l| l["Value"].as_str().unwrap()).collect();
            // By their names: only Chinese comes before English here.
            let all = if listed == "cmn" { ["cmn", "eng"] } else { ["eng", listed] };
            assert_eq!(values, all, "{kind}: {tag}");
        }
    }

    // Not by one in an episode the profile doesn't see.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", first).await;
    limit(&s, &user, hiding("Gore")).await;
    finds(&s, &token, &[(of("Series", "SubtitleLanguages=yue"), &[])]).await;
    let filters = s.get(&token, "/Items/Filters2?IncludeItemTypes=Series").await;
    assert_eq!(names(filters["SubtitleLanguages"].as_array().unwrap()), ["English"]);
}

#[tokio::test]
async fn item_sorts_page_by_the_play_count_and_date_apps_read() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let movies = films(&s, &[(90, "Alpha", 2001), (91, "Beta", 2001)]).await;
    let reversed = ids(&[movies[1], movies[0]]);
    let set = async |id, patch| {
        let uri = format!("/UserItems/{}/UserData", hex(id));
        let answer = s.send(Method::POST, &uri, Some(patch), Some(&token)).await;
        assert_eq!(answer.status(), axum::http::StatusCode::OK);
    };
    // Even when the native mark has a date, a client can have written
    // Played without one. A null date precedes even a pre-epoch one.
    set(movies[0], json!({"PlayCount": 0, "LastPlayedDate": "1969-12-31T23:59:59Z"})).await;
    set(movies[1], json!({"PlayCount": -1, "Played": true})).await;
    for key in ["DatePlayed", "PlayCount"] {
        let uri = format!("/Items?Recursive=true&IncludeItemTypes=Movie&SortBy={key}");
        let rows = s.items(&token, &uri).await;
        assert_eq!(names(&rows), ["Beta", "Alpha"]);
        assert_eq!(rows[0]["UserData"]["PlayCount"], -1);
        assert!(rows[0]["UserData"]["LastPlayedDate"].is_null());
        assert_eq!(names(&s.items(&token, &format!("{uri}&SortOrder=Descending")).await), ["Alpha", "Beta"]);
    }
    set(movies[1], json!({"Played": false})).await;
    for (alpha, beta, later, earlier) in [
        (4, 2, "2025-01-01T00:00:00Z", "2024-01-01T00:00:00Z"),
        (1_000_002, 1_000_001, "2025-01-01T00:00:00.0000002Z", "2025-01-01T00:00:00.0000001Z"),
        (2, 2, "1969-12-31T23:59:59.9999999Z", "1969-12-31T23:59:59.9999999Z"),
    ] {
        set(movies[0], json!({"PlayCount": alpha, "LastPlayedDate": later})).await;
        set(movies[1], json!({"PlayCount": beta, "LastPlayedDate": earlier})).await;
        for key in ["DatePlayed", "PlayCount"] {
            for order in ["Ascending", "Descending"] {
                let expected =
                    if order == "Ascending" && alpha != beta { ["Beta", "Alpha"] } else { ["Alpha", "Beta"] };
                let sort = format!("SortBy={key}&SortOrder={order}");
                for path in ["/Items".to_owned(), format!("/Users/{user}/Items")] {
                    let uri = format!("{path}?Recursive=true&IncludeItemTypes=Movie&{sort}");
                    let all = s.items(&token, &uri).await;
                    assert_eq!(names(&all), expected, "{uri}");
                    for (index, row) in all.iter().enumerate() {
                        assert_eq!(row["UserData"]["Played"], false);
                        assert_eq!(row["UserData"]["PlayCount"], if expected[index] == "Alpha" { alpha } else { beta });
                        let page =
                            s.get(&token, &format!("{uri}&Limit=1&StartIndex={index}&EnableUserData=false")).await;
                        assert_eq!(page["TotalRecordCount"], 2);
                        assert_eq!(page["Items"][0]["Name"], expected[index]);
                        assert!(page["Items"][0].get("UserData").is_none());
                    }
                }
                let uri = format!("/Items?Ids={reversed}&{sort}");
                assert_eq!(names(&s.items(&token, &uri).await), expected);
            }
        }
    }
    // A native mark with no imported date sorts after a pre-epoch date.
    run(&s.db, "UPDATE work_states SET watched = 1, last_watched = 1000 WHERE work_id = ?1", movies[0]).await;
    let uri = "/Items?Recursive=true&IncludeItemTypes=Movie&SortBy=PlayCount,DatePlayed";
    assert_eq!(names(&s.items(&token, uri).await), ["Beta", "Alpha"]);
}
