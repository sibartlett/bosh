//! The calls of Jellyfin's web client that other apps don't make, as its
//! pages make them: genres and studios, where a title is and what it's in,
//! what plays before it, and the settings it saves (specs/jellyfin.md).

#![allow(clippy::unwrap_used)]

use axum::body::Body;
use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use uuid::Uuid;

use crate::cast_receiver::{any_origin_reads, closed_to_others};
use crate::shapes;
use crate::swiftfin::{
    PASSWORD, Server, box_set_of, check_item, film, hex, hiding, json, limit, names, run, season, server, work,
};

/// Another library, of films, as the catalog keeps it: its id.
async fn films(s: &Server, n: u128, name: &str) -> Uuid {
    let id = Uuid::from_u128(n);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO libraries (id, name, kind, position, language, country, created, seq)
         VALUES (?1, ?2, 'movies', ?3, 'en', 'US', 0, 0)",
    )
    .bind(id)
    .bind(name)
    .bind(i64::try_from(n).unwrap())
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    id
}

async fn status(s: &Server, token: &str, uri: &str) -> StatusCode {
    s.send(Method::GET, uri, None, Some(token)).await.status()
}

/// The views' names, in the order `/UserViews` lists them.
async fn views(s: &Server, token: &str, user: &str) -> Vec<String> {
    let views = s.items(token, &format!("/UserViews?userId={user}")).await;
    names(&views).into_iter().map(str::to_owned).collect()
}

#[tokio::test]
async fn genres_and_studios_are_listed_and_open_their_titles() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let library = hex(s.library);
    for show in ["Severance", "Bluey"] {
        let sql = "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'studio', 'Endeavor', 9)";
        run(&s.db, sql, work(&s.db, "show", show).await).await;
    }
    // The Genres tab of a library of shows.
    let tab = format!(
        "/Genres?SortBy=SortName&SortOrder=Ascending&IncludeItemTypes=Series&Recursive=true&EnableTotalRecordCount=false&ParentId={library}&userId={user}"
    );
    let genres = s.items(&token, &tab).await;
    assert_eq!(names(&genres), ["Animation", "Comedy", "Drama"]);
    assert!(genres.iter().all(|g| g["Type"] == "Genre"), "{genres:?}");
    // One opened as its page does: by its id, then its titles by it.
    let drama = genres[2]["Id"].as_str().unwrap();
    let opened = s.get(&token, &format!("/Users/{user}/Items/{drama}")).await;
    check_item(&opened);
    assert_eq!((opened["Name"].as_str(), opened["Type"].as_str()), (Some("Drama"), Some("Genre")));
    let titles = format!("/Users/{user}/Items?GenreIds={drama}&IncludeItemTypes=Series&Recursive=true");
    assert_eq!(names(&s.items(&token, &titles).await), ["Severance"]);

    // The networks tab.
    let studios = s.items(&token, &format!("/Studios?IncludeItemTypes=Series&ParentId={library}&userId={user}")).await;
    let endeavor: Vec<&Value> = studios.iter().filter(|x| x["Name"] == "Endeavor").collect();
    assert_eq!(endeavor.len(), 1, "once, however many titles it has: {studios:?}");
    assert_eq!(endeavor[0]["Type"], "Studio");
    let id = endeavor[0]["Id"].as_str().unwrap();
    assert_eq!(s.get(&token, &format!("/Users/{user}/Items/{id}")).await["Name"], "Endeavor");
    let titles = format!("/Users/{user}/Items?StudioIds={id}&IncludeItemTypes=Series&Recursive=true");
    assert_eq!(names(&s.items(&token, &titles).await), ["Bluey", "Severance"]);

    // Sorted, paged and narrowed.
    let page = s.get(&token, &format!("{tab}&StartIndex=1&Limit=1")).await;
    assert_eq!(names(page["Items"].as_array().unwrap()), ["Comedy"]);
    assert_eq!((page["TotalRecordCount"].as_i64(), page["StartIndex"].as_i64()), (Some(3), Some(1)));
    assert!(s.items(&token, "/Genres?StartIndex=50").await.is_empty());
    for (asked, found) in [
        ("SortOrder=Descending", vec!["Drama", "Comedy", "Animation"]),
        ("NameStartsWith=c", vec!["Comedy"]),
        ("NameStartsWithOrGreater=C", vec!["Comedy", "Drama"]),
        ("NameLessThan=C", vec!["Animation"]),
        ("SearchTerm=RAM", vec!["Drama"]),
        ("IncludeItemTypes=Episode", vec!["Animation", "Comedy", "Drama"]),
        // Nothing of the kind, or in no library here; and favorites, which
        // the Favorites page asks for, are titles only.
        ("IncludeItemTypes=Movie", vec![]),
        ("IncludeItemTypes=MusicAlbum", vec![]),
        // All but what's left out, unless some are asked for.
        ("ExcludeItemTypes=Series", vec![]),
        ("ExcludeItemTypes=Movie,Episode", vec!["Animation", "Comedy", "Drama"]),
        ("ExcludeItemTypes=Series&IncludeItemTypes=Series", vec!["Animation", "Comedy", "Drama"]),
        ("ParentId=00000000000000000000000000000077", vec![]),
        ("IsFavorite=true", vec![]),
        ("Filters=IsFavorite", vec![]),
        ("Filters=Dislikes", vec![]),
    ] {
        assert_eq!(names(&s.items(&token, &format!("/Genres?{asked}")).await), found, "{asked}");
    }
    // Films and shows apart, and studios as genres.
    let matinee = film(&s, 90, "Matinee", 2001).await;
    for sql in [
        "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'genre', 'Musical', 0)",
        "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'studio', 'Big Pictures', 0)",
    ] {
        run(&s.db, sql, matinee).await;
    }
    for (asked, found) in [
        ("/Genres?ExcludeItemTypes=Series", &["Musical"][..]),
        ("/Studios?ExcludeItemTypes=Series", &["Big Pictures"]),
        ("/Studios?ExcludeItemTypes=Movie", &["A Network", "Endeavor"]),
    ] {
        assert_eq!(names(&s.items(&token, asked).await), found, "{asked}");
    }
    run(&s.db, "DELETE FROM works WHERE id = ?1", matinee).await;
    for uri in ["/Artists?Filters=IsFavorite&Recursive=true", "/Artists/AlbumArtists"] {
        assert!(s.items(&token, uri).await.is_empty(), "{uri}");
    }

    // One written in two cases, the letter not an ASCII one, is one: named
    // the same listed and opened, with the titles of both.
    for (show, genre) in [("Severance", "École"), ("Bluey", "école")] {
        let sql = if genre == "École" {
            "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'genre', 'École', 8)"
        } else {
            "INSERT INTO work_tags (work_id, kind, value, position) VALUES (?1, 'genre', 'école', 8)"
        };
        run(&s.db, sql, work(&s.db, "show", show).await).await;
    }
    let schools = s.items(&token, "/Genres?SearchTerm=cole").await;
    assert_eq!(schools.len(), 1, "{schools:?}");
    let id = schools[0]["Id"].as_str().unwrap();
    assert_eq!(s.get(&token, &format!("/Items/{id}")).await["Name"], schools[0]["Name"]);
    for by in ["ParentId", "GenreIds"] {
        let titles = format!("/Items?{by}={id}&IncludeItemTypes=Series&Recursive=true");
        assert_eq!(names(&s.items(&token, &titles).await), ["Bluey", "Severance"], "{by}");
    }
    // By name too, in either case, or in one no title has it in.
    for (show, sql) in [
        ("Severance", "UPDATE work_tags SET value = 'Études' WHERE value = 'Endeavor' AND work_id = ?1"),
        ("Bluey", "UPDATE work_tags SET value = 'études' WHERE value = 'Endeavor' AND work_id = ?1"),
    ] {
        run(&s.db, sql, work(&s.db, "show", show).await).await;
    }
    let shows = [work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await].map(hex).join(",");
    let both = ["Bluey", "Severance"];
    for (asked, found) in [
        ("Genres=%C3%89cole", &both[..]),
        ("Genres=%C3%A9cole", &both),
        ("Genres=%C3%89COLE", &both),
        ("Genres=%C3%A9cole|Western", &both),
        ("Genres=%C3%A9cole&Studios=%C3%89tudes", &both),
        ("Studios=%C3%A9tudes", &both),
        // A name and an id are both asked for; a name nothing has, none.
        (&format!("Genres=drama&GenreIds={id}"), &["Severance"]),
        ("Genres=%C3%A9cole&Studios=Western", &[]),
        ("Genres=ecole", &[]),
    ] {
        let titles = format!("/Items?{asked}&IncludeItemTypes=Series&Recursive=true");
        assert_eq!(names(&s.items(&token, &titles).await), found, "{asked}");
        let named = format!("/Items?{asked}&Ids={shows}&SortBy=SortName");
        assert_eq!(names(&s.items(&token, &named).await), found, "{asked}, of those named");
    }

    // Another profile's, and one its limits leave out.
    let other = hex(Uuid::from_u128(5));
    for path in ["Genres", "Studios", "Artists"] {
        assert_eq!(status(&s, &token, &format!("/{path}?userId={other}")).await, StatusCode::NOT_FOUND, "{path}");
        assert_eq!(s.send(Method::GET, &format!("/{path}"), None, None).await.status(), StatusCode::UNAUTHORIZED);
    }
    let severance = work(&s.db, "show", "Severance").await;
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    for asked in ["", "?ExcludeItemTypes=Movie"] {
        assert!(!names(&s.items(&token, &format!("/Genres{asked}")).await).contains(&"Drama"), "{asked}");
    }
    assert_eq!(status(&s, &token, &format!("/Users/{user}/Items/{drama}")).await, StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn a_title_says_what_its_in_and_nothing_plays_before_it() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let first = season(&s.db, severance, 1).await;
    let episode = work(&s.db, "episode", "Half Loop").await;
    let ancestors = async |id: Uuid| {
        let above = s.get(&token, &format!("/Items/{}/Ancestors?userId={user}", hex(id))).await;
        let above = above.as_array().unwrap().clone();
        above.iter().for_each(check_item);
        above
            .iter()
            .map(|a| (a["Type"].as_str().unwrap().to_owned(), a["Id"].as_str().unwrap().to_owned()))
            .collect::<Vec<_>>()
    };
    let library = ("CollectionFolder".to_owned(), hex(s.library));
    let show = ("Series".to_owned(), hex(severance));
    assert_eq!(ancestors(episode).await, [("Season".to_owned(), hex(first)), show.clone(), library.clone()]);
    assert_eq!(ancestors(first).await, [show, library.clone()]);
    assert_eq!(ancestors(severance).await, std::slice::from_ref(&library));
    assert!(ancestors(s.library).await.is_empty());
    let missing = format!("/Items/{}/Ancestors", hex(Uuid::from_u128(5)));
    assert_eq!(status(&s, &token, &missing).await, StatusCode::NOT_FOUND);

    // Its show in two libraries, the episode in the second alone.
    let second = films(&s, 1003, "More shows").await;
    let mut tx = s.db.write().await.unwrap();
    for (sql, work) in [
        (
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
          VALUES (?2, ?1, ?1, 'show', 1, 1, 0)",
            severance,
        ),
        ("UPDATE library_works SET library_id = ?2 WHERE work_id = ?1", episode),
    ] {
        sqlx::query(sql).bind(work).bind(second).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();
    assert_eq!(ancestors(episode).await.last().unwrap().1, hex(second));
    assert_eq!(ancestors(severance).await, [library]);

    // The collections and the box set a film is in.
    let pair = [film(&s, 91, "Second", 2005).await, film(&s, 90, "First", 2001).await];
    box_set_of(&s, 77, &pair).await;
    let made = format!("/Collections?name=Rainy%20days&ids={},{}", hex(pair[0]), hex(severance));
    assert_eq!(s.send(Method::POST, &made, None, Some(&token)).await.status(), StatusCode::OK);
    let collections = |id: Uuid| format!("/Items/{}/Collections?userId={user}", hex(id));
    let sets = s.items(&token, &collections(pair[0])).await;
    assert_eq!(names(&sets), ["Rainy days", "The Films"]);
    assert!(sets.iter().all(|x| x["Type"] == "BoxSet"), "{sets:?}");
    let page = s.get(&token, &format!("{}&startIndex=1&limit=1", collections(pair[0]))).await;
    assert_eq!(names(page["Items"].as_array().unwrap()), ["The Films"]);
    assert_eq!(page["TotalRecordCount"], 2);
    assert_eq!(names(&s.items(&token, &collections(pair[1])).await), ["The Films"]);
    assert_eq!(names(&s.items(&token, &collections(severance)).await), ["Rainy days"]);
    assert!(s.items(&token, &collections(episode)).await.is_empty());

    for uri in [format!("/Users/{user}/Items/{}/Intros", hex(episode)), format!("/Items/{}/Intros", hex(episode))] {
        assert!(s.items(&token, &uri).await.is_empty(), "{uri}");
    }

    // A profile its limits keep from the show isn't told where it is.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    for hidden in [severance, episode] {
        let path = format!("/Items/{}/Ancestors", hex(hidden));
        assert_eq!(status(&s, &token, &path).await, StatusCode::NOT_FOUND);
    }
    assert!(s.items(&token, &collections(severance)).await.is_empty());
    let other = hex(Uuid::from_u128(5));
    for path in ["Ancestors", "Collections"] {
        let uri = format!("/Items/{}/{path}?userId={other}", hex(pair[0]));
        assert_eq!(status(&s, &token, &uri).await, StatusCode::NOT_FOUND, "{path}");
    }
}

#[tokio::test]
async fn the_order_of_libraries_is_saved_and_what_the_profile_hides_is_kept() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let profile = Uuid::parse_str(&user).unwrap();
    let (cinema, kids) = (films(&s, 1001, "Cinema").await, films(&s, 1002, "Kids").await);
    let shows = s.library;
    assert_eq!(views(&s, &token, &user).await, ["TV Shows", "Cinema", "Kids"]);
    // As its settings do: the user read, one setting changed, all sent back.
    let read = async || s.get(&token, &format!("/Users/{user}")).await["Configuration"].clone();
    let save = async |uri: String, configuration: &Value| {
        s.send(Method::POST, &uri, Some(configuration.clone()), Some(&token)).await.status()
    };
    let named = format!("/Users/{user}/Configuration");
    let mut configuration = read().await;
    shapes::check("UserConfiguration", &configuration);
    assert_eq!(configuration["OrderedViews"], json!([]), "it follows the shared order");
    s.catalog.set_profile_libraries(profile, None, &[cinema]).await.unwrap();

    configuration["OrderedViews"] = json!([hex(kids), hex(shows), hex(cinema)]);
    assert_eq!(save(named.clone(), &configuration).await, StatusCode::NO_CONTENT);
    assert_eq!(views(&s, &token, &user).await, ["Kids", "TV Shows", "Cinema"]);
    let root = s.items(&token, &format!("/Users/{user}/Items")).await;
    assert_eq!(names(&root), ["Kids", "TV Shows", "Cinema"], "as apps that list them so have them too");
    let configuration = read().await;
    shapes::check("UserConfiguration", &configuration);
    assert_eq!(configuration["OrderedViews"], json!([hex(kids), hex(shows), hex(cinema)]));
    let me = s.get(&token, "/Users/Me").await;
    assert_eq!(me["Configuration"], configuration);
    let hidden = async || {
        let listed = s.catalog.profile_libraries(profile).await.unwrap();
        listed.into_iter().filter(|l| l.hidden).map(|l| l.library.id).collect::<Vec<_>>()
    };
    assert_eq!(hidden().await, [cinema], "its page has no box for a library, so sends none hidden");

    // Sent back as read, empty, or with nothing it knows: no change.
    let views_of = hex(Uuid::from_u128(5));
    for ordered in
        [configuration["OrderedViews"].clone(), json!([]), json!(null), json!("x"), json!([views_of, 3, "x"])]
    {
        let sent = json!({ "OrderedViews": ordered, "MyMediaExcludes": [hex(kids)] });
        assert_eq!(save(named.clone(), &sent).await, StatusCode::NO_CONTENT, "{sent}");
        assert_eq!(views(&s, &token, &user).await, ["Kids", "TV Shows", "Cinema"], "{sent}");
    }
    assert_eq!(save(named, &json!({})).await, StatusCode::NO_CONTENT);
    assert_eq!(hidden().await, [cinema]);
    // Some of them, at the newer address: the rest keep their places.
    let sent = json!({ "OrderedViews": [hex(cinema), hex(kids)] });
    assert_eq!(save(format!("/Users/Configuration?userId={user}"), &sent).await, StatusCode::NO_CONTENT);
    assert_eq!(views(&s, &token, &user).await, ["Cinema", "TV Shows", "Kids"]);

    // A library the profile isn't given is neither told of nor moved.
    let seen = limits::Limits { libraries: Some(vec![shows, kids]), ..limits::Limits::default() };
    limit(&s, &user, seen).await;
    assert_eq!(read().await["OrderedViews"], json!([hex(shows), hex(kids)]));
    let sent = json!({ "OrderedViews": [hex(kids), hex(cinema), hex(shows)] });
    assert_eq!(save("/Users/Configuration".into(), &sent).await, StatusCode::NO_CONTENT);
    assert_eq!(views(&s, &token, &user).await, ["Kids", "TV Shows"]);
    let order = s.catalog.profile_libraries(profile).await.unwrap();
    assert_eq!(order.iter().map(|l| l.library.id).collect::<Vec<_>>(), [cinema, kids, shows]);

    let other = hex(Uuid::from_u128(5));
    for uri in [format!("/Users/{other}/Configuration"), format!("/Users/Configuration?userId={other}")] {
        assert_eq!(save(uri, &json!({})).await, StatusCode::NOT_FOUND);
    }
    let unsigned = s.send(Method::POST, "/Users/Configuration", Some(json!({})), None).await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn both_configuration_routes_return_the_saved_profile_at_the_next_sign_in() {
    let s = server().await;
    let (mut token, user) = s.sign_in().await;
    let cinema = films(&s, 1001, "Cinema").await;
    let profile = Uuid::parse_str(&user).unwrap();
    s.catalog.set_profile_libraries(profile, None, &[cinema]).await.unwrap();
    let mut config = s.get(&token, "/Users/Me").await["Configuration"].take();
    for (path, audio, subtitle, mode, autoplay, order) in [
        (format!("/Users/Configuration?userId={user}"), "fre", "ger", "Always", false, [cinema, s.library]),
        (format!("/Users/{user}/Configuration"), "OriginalLanguage", "spa", "OnlyForced", true, [s.library, cinema]),
    ] {
        config["AudioLanguagePreference"] = json!(audio);
        config["SubtitleLanguagePreference"] = json!(subtitle);
        config["SubtitleMode"] = json!(mode);
        config["EnableNextEpisodeAutoPlay"] = json!(autoplay);
        config["OrderedViews"] = json!(order.map(hex));
        let answer = s.send(Method::POST, &path, Some(config.clone()), Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
        let body = json!({ "Username": "sam", "Pw": PASSWORD });
        let login = json(s.send(Method::POST, "/Users/AuthenticateByName", Some(body), None).await).await;
        token = login["AccessToken"].as_str().unwrap().to_owned();
        assert_eq!(login["User"]["Configuration"], config, "{path}");
        assert_eq!(s.get(&token, "/Users/Me").await["Configuration"], config, "{path}");
        let libraries = s.catalog.profile_libraries(profile).await.unwrap();
        assert!(libraries.iter().any(|l| l.library.id == cinema && l.hidden));
    }
}

/// jellyfin-web's Playback and Subtitles pages (`playbackSettings.js`,
/// `subtitlesettings.js`): the user read, what their form has set in its
/// configuration, and the whole of it sent back.
#[tokio::test]
async fn languages_and_subtitles_set_in_an_app_are_the_profiles_own() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let profile = Uuid::parse_str(&user).unwrap();
    let named = format!("/Users/{user}/Configuration");
    let read = async || s.get(&token, &format!("/Users/{user}")).await["Configuration"].clone();
    let shown = async || {
        let read = read().await;
        shapes::check("UserConfiguration", &read);
        ["AudioLanguagePreference", "SubtitleLanguagePreference", "SubtitleMode"].map(|name| read[name].clone())
    };
    let kept = async || -> (Option<String>, Option<String>, String) {
        sqlx::query_as("SELECT audio_language, subtitle_language, subtitles FROM profiles WHERE id = ?1")
            .bind(profile)
            .fetch_one(s.db.read())
            .await
            .unwrap()
    };
    let save = async |changed: Value| {
        let mut configuration = read().await;
        configuration.as_object_mut().unwrap().extend(changed.as_object().unwrap().clone());
        let answer = s.send(Method::POST, &named, Some(configuration), Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT, "{changed}");
    };
    let row = |audio: Option<&str>, subtitle: Option<&str>, subtitles: &str| {
        (audio.map(str::to_owned), subtitle.map(str::to_owned), subtitles.to_owned())
    };

    // A new profile's are its own language, the server's English, and
    // subtitles when the audio isn't in it. Its language is played, not
    // the file's default track whatever its language.
    assert_eq!(shown().await, ["eng", "eng", "Smart"]);
    assert_eq!(read().await["PlayDefaultAudioTrack"], json!(false));
    // Another setting saved, or none: they stay as they are.
    for changed in
        [json!({}), json!({ "EnableNextEpisodeAutoPlay": false }), json!({ "OrderedViews": [hex(s.library)] })]
    {
        save(changed).await;
        assert_eq!(kept().await, row(None, None, "foreign"));
    }

    // The Playback page, then the Subtitles page, each twice.
    for _ in 0..2 {
        save(json!({ "AudioLanguagePreference": "fre", "PlayDefaultAudioTrack": false })).await;
        assert_eq!(kept().await, row(Some("fr"), None, "foreign"));
    }
    for _ in 0..2 {
        save(json!({ "SubtitleLanguagePreference": "ger", "SubtitleMode": "Always" })).await;
        assert_eq!(kept().await, row(Some("fr"), Some("de"), "always"));
    }
    assert_eq!(shown().await, ["fre", "ger", "Always"]);
    save(json!({ "AudioLanguagePreference": "OriginalLanguage", "SubtitleMode": "OnlyForced" })).await;
    assert_eq!(kept().await, row(Some("original"), Some("de"), "off"));
    assert_eq!(shown().await, ["OriginalLanguage", "ger", "OnlyForced"]);
    save(json!({ "SubtitleMode": "Smart" })).await;
    assert_eq!(kept().await, row(Some("original"), Some("de"), "foreign"));

    // What Bosh has nothing like changes nothing, and is read back as it is.
    for changed in [
        json!({ "SubtitleMode": "Default" }),
        json!({ "SubtitleMode": "None" }),
        json!({ "SubtitleMode": "Sometimes" }),
        json!({ "SubtitleMode": null }),
        json!({ "AudioLanguagePreference": "", "SubtitleLanguagePreference": "" }),
        json!({ "AudioLanguagePreference": null, "SubtitleLanguagePreference": null }),
        json!({ "AudioLanguagePreference": "xx", "SubtitleLanguagePreference": "OriginalLanguage" }),
        json!({ "AudioLanguagePreference": 3, "SubtitleLanguagePreference": ["eng"], "SubtitleMode": 4 }),
    ] {
        save(changed.clone()).await;
        assert_eq!(kept().await, row(Some("original"), Some("de"), "foreign"), "{changed}");
        assert_eq!(shown().await, ["OriginalLanguage", "ger", "Smart"], "{changed}");
    }

    // A language with a region, chosen in Bosh, is told without it, and
    // isn't lost when it's sent back so.
    let region = "UPDATE profiles SET audio_language = 'pt-BR', subtitle_language = 'zh-Hant', subtitles = 'always'
                  WHERE id = ?1";
    run(&s.db, region, profile).await;
    assert_eq!(shown().await, ["por", "chi", "Always"]);
    save(json!({ "SubtitleMode": "Smart" })).await;
    assert_eq!(kept().await, row(Some("pt-BR"), Some("zh-Hant"), "foreign"));
    // Nor is following its own language made a choice of that language.
    run(&s.db, "UPDATE profiles SET audio_language = NULL, subtitle_language = NULL WHERE id = ?1", profile).await;
    save(json!({ "AudioLanguagePreference": "eng", "SubtitleLanguagePreference": "eng" })).await;
    assert_eq!(kept().await, row(None, None, "foreign"));

    // An app that keeps what it read as it started, and sends it back with
    // one setting of its own changed (as Streamyfin does), undoes nothing
    // set in Bosh since.
    let send = async |configuration: &Value| {
        let answer = s.send(Method::POST, &named, Some(configuration.clone()), Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT);
    };
    let mut started = read().await;
    let since =
        "UPDATE profiles SET audio_language = 'ja', subtitle_language = 'pt-BR', subtitles = 'off' WHERE id = ?1";
    run(&s.db, since, profile).await;
    started["RememberAudioSelections"] = json!(false);
    send(&started).await;
    assert_eq!(kept().await, row(Some("ja"), Some("pt-BR"), "off"));
    started["AudioLanguagePreference"] = json!("ger");
    send(&started).await;
    assert_eq!(kept().await, row(Some("de"), Some("pt-BR"), "off"));
    // What it sent is what it has from then on: sent again it's no choice,
    // and the first is one again.
    run(&s.db, since, profile).await;
    send(&started).await;
    assert_eq!(kept().await, row(Some("ja"), Some("pt-BR"), "off"));
    started["AudioLanguagePreference"] = json!("eng");
    send(&started).await;
    assert_eq!(kept().await, row(Some("en"), Some("pt-BR"), "off"));
    run(&s.db, "UPDATE profiles SET audio_language = NULL, subtitle_language = NULL WHERE id = ?1", profile).await;
    save(json!({ "SubtitleMode": "Smart" })).await;

    // Only the profile's own, whatever its limits; and by the token alone.
    limit(&s, &user, hiding("Gore")).await;
    save(json!({ "SubtitleLanguagePreference": "spa" })).await;
    assert_eq!(kept().await, row(None, Some("es"), "foreign"));
    let sent =
        json!({ "AudioLanguagePreference": "jpn", "SubtitleLanguagePreference": "jpn", "SubtitleMode": "Always" });
    let other = hex(Uuid::from_u128(5));
    for uri in [format!("/Users/{other}/Configuration"), format!("/Users/Configuration?userId={other}")] {
        let answer = s.send(Method::POST, &uri, Some(sent.clone()), Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    let unsigned = s.send(Method::POST, "/Users/Configuration", Some(sent), None).await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
    assert_eq!(kept().await, row(None, Some("es"), "foreign"));
}

/// jellyfin-web's Playback page (`chkEpisodeAutoPlay`): "Play next episode
/// automatically" is the profile's Autoplay.
#[tokio::test]
async fn playing_the_next_episode_set_in_an_app_is_the_profiles_autoplay() {
    const NEXT: &str = "EnableNextEpisodeAutoPlay";
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let profile = Uuid::parse_str(&user).unwrap();
    let named = format!("/Users/{user}/Configuration");
    let read = async |token: &str| s.get(token, &format!("/Users/{user}")).await["Configuration"].clone();
    let kept = async || -> bool {
        let sql = "SELECT autoplay FROM profiles WHERE id = ?1";
        sqlx::query_scalar(sql).bind(profile).fetch_one(s.db.read()).await.unwrap()
    };
    // As the web client's switch keeps it.
    let set = async |on: bool| {
        let mut tx = s.db.write().await.unwrap();
        let sql = "UPDATE profiles SET autoplay = ?2 WHERE id = ?1";
        sqlx::query(sql).bind(profile).bind(on).execute(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
    };
    let send = async |token: &str, configuration: &Value| {
        let answer = s.send(Method::POST, &named, Some(configuration.clone()), Some(token)).await;
        assert_eq!(answer.status(), StatusCode::NO_CONTENT, "{configuration}");
    };
    let with = |configuration: &Value, next: Value| {
        let mut configuration = configuration.clone();
        configuration[NEXT] = next;
        configuration
    };

    // On for a new profile, then as the app sets it, each twice.
    let first = read(&token).await;
    assert_eq!((&first[NEXT], kept().await), (&json!(true), true));
    for on in [false, false, true, true, false] {
        let now = read(&token).await;
        send(&token, &with(&now, json!(on))).await;
        assert_eq!((read(&token).await[NEXT].clone(), kept().await), (json!(on), on));
    }
    // Another app is told so, as it signs in too.
    let body = json!({ "Username": "sam", "Pw": PASSWORD });
    let signed_in = json(s.send(Method::POST, "/Users/AuthenticateByName", Some(body), None).await).await;
    assert_eq!(signed_in["User"]["Configuration"][NEXT], json!(false));
    let other = signed_in["AccessToken"].as_str().unwrap().to_owned();
    let others = read(&other).await;
    assert_eq!(others[NEXT], json!(false));

    // Another setting saved, or a value that's neither, leaves it as it is.
    for on in [true, false] {
        set(on).await;
        let now = read(&token).await;
        assert_eq!(now[NEXT], json!(on));
        for changed in [
            json!({ "SubtitleMode": "Always" }),
            json!({ "OrderedViews": [hex(s.library)] }),
            json!({}),
            json!({ NEXT: null }),
            json!({ NEXT: "maybe" }),
        ] {
            let mut sent = now.clone();
            sent.as_object_mut().unwrap().extend(changed.as_object().unwrap().clone());
            send(&token, &sent).await;
            // And the change alone.
            send(&token, &changed).await;
            assert_eq!(kept().await, on, "{changed}");
        }
    }

    // An app that sends back what it read before it was changed in Bosh, or
    // in another app, with a setting of its own, undoes neither way.
    for on in [true, false] {
        set(!on).await;
        let started = read(&token).await;
        set(on).await;
        for language in ["fre", "ger"] {
            let mut sent = started.clone();
            sent["AudioLanguagePreference"] = json!(language);
            send(&token, &sent).await;
            assert_eq!(kept().await, on);
        }
        // Set there, as text too, it's as set, and what the app has from then on.
        send(&token, &with(&started, json!(on))).await;
        assert_eq!(kept().await, on);
        send(&token, &with(&started, json!(if on { "False" } else { "True" }))).await;
        assert_eq!(kept().await, !on);
    }
    // The other app was told off, and it's on now: what it was told changes
    // nothing.
    set(true).await;
    send(&other, &others).await;
    assert!(kept().await);

    // The profile's own alone, whatever its limits.
    limit(&s, &user, hiding("Gore")).await;
    send(&token, &json!({ NEXT: false })).await;
    assert!(!kept().await);
    let on = json!({ NEXT: true });
    let someone = hex(Uuid::from_u128(5));
    for uri in [format!("/Users/{someone}/Configuration"), format!("/Users/Configuration?userId={someone}")] {
        let answer = s.send(Method::POST, &uri, Some(on.clone()), Some(&token)).await;
        assert_eq!(answer.status(), StatusCode::NOT_FOUND, "{uri}");
    }
    let unsigned = s.send(Method::POST, "/Users/Configuration", Some(on), None).await;
    assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED);
    assert!(!kept().await);
}

#[tokio::test]
async fn it_finds_no_groups_and_no_fallback_font() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    assert_eq!(s.get(&token, "/SyncPlay/List").await, json!([]));
    assert_eq!(s.get(&token, "/System/Configuration/encoding").await, json!({ "EnableFallbackFont": false }));
    assert_eq!(status(&s, &token, "/System/Configuration/network").await, StatusCode::NOT_FOUND);
    for uri in ["/SyncPlay/List", "/System/Configuration/encoding"] {
        let unsigned = s.send(Method::GET, uri, None, None).await;
        assert_eq!(unsigned.status(), StatusCode::UNAUTHORIZED, "{uri}");
        assert_eq!(json(unsigned).await.get("EnableFallbackFont"), None);
    }
}

/// How many a listing answers, of how many, and from where.
fn counts(answer: &Value) -> (usize, i64, i64) {
    let number = |name: &str| answer[name].as_i64().unwrap();
    (answer["Items"].as_array().unwrap().len(), number("TotalRecordCount"), number("StartIndex"))
}

#[tokio::test]
async fn home_continues_watching_and_has_nothing_to_listen_to_or_read() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    for episode in ["Good News About Hell", "Half Loop"] {
        s.play(&token, &user, work(&s.db, "episode", episode).await, 330_000).await;
    }
    // Home's three rows, as it asks for them (`resume.ts`), and the older
    // address.
    let row = |media: &str| {
        format!(
            "/UserItems/Resume?userId={user}&limit=12&fields=PrimaryImageAspectRatio&imageTypeLimit=1\
             &enableImageTypes=Primary,Backdrop,Thumb&enableTotalRecordCount=false&mediaTypes={media}"
        )
    };
    let older = |asked: &str| format!("/Users/{user}/Items/Resume?{asked}");
    for uri in [row("Video"), older("MediaTypes=Video"), older("")] {
        assert_eq!(names(&s.items(&token, &uri).await).len(), 2, "{uri}");
    }
    for uri in [row("Audio"), row("Book"), older("MediaTypes=Audio"), older("MediaTypes=Audio,Book")] {
        assert_eq!(counts(&s.get(&token, &uri).await), (0, 0, 0), "{uri}");
    }
    for (asked, found) in [
        ("mediaTypes=Audio&mediaTypes=Video", (2, 2, 0)),
        ("mediaTypes=video,nonsense", (2, 2, 0)),
        ("mediaTypes=Unknown", (0, 0, 0)),
        // None Jellyfin knows: not asked.
        ("mediaTypes=nonsense", (2, 2, 0)),
        ("mediaTypes=", (2, 2, 0)),
        // With the rest of what's asked.
        ("mediaTypes=Video&includeItemTypes=Episode", (2, 2, 0)),
        ("mediaTypes=Video&includeItemTypes=Movie", (0, 0, 0)),
        ("mediaTypes=Audio&includeItemTypes=Episode", (0, 0, 0)),
        ("mediaTypes=Audio&startIndex=3", (0, 0, 3)),
        ("excludeItemTypes=Episode", (0, 0, 0)),
        ("excludeItemTypes=Movie", (2, 2, 0)),
        ("excludeItemTypes=Episode&includeItemTypes=Episode", (2, 2, 0)),
        ("mediaTypes=Video&startIndex=1&limit=5", (1, 2, 1)),
        ("mediaTypes=Video&limit=0", (0, 2, 0)),
        // Past the end, as asked.
        ("mediaTypes=Video&startIndex=40&limit=5", (0, 2, 40)),
        ("startIndex=-1", (2, 2, 0)),
    ] {
        assert_eq!(counts(&s.get(&token, &format!("/UserItems/Resume?{asked}")).await), found, "{asked}");
    }
    for media in ["Audio", "Video"] {
        let uri = format!("/UserItems/Resume?mediaTypes={media}&parentId=nonsense");
        assert_eq!(status(&s, &token, &uri).await, StatusCode::NOT_FOUND, "{media}");
    }
}

#[tokio::test]
async fn lists_keep_the_media_asked_for() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let cinema = films(&s, 1001, "Cinema").await;
    let pair = [film(&s, 90, "First", 2001).await, film(&s, 91, "Second", 2005).await];
    run(&s.db, "UPDATE library_works SET library_id = ?1 WHERE kind = 'movie'", cinema).await;
    box_set_of(&s, 77, &pair).await;
    let bluey = work(&s.db, "show", "Bluey").await;
    let series = hex(work(&s.db, "show", "Severance").await);
    let made = s.send(Method::POST, &format!("/Playlists?name=Mine&ids={}", hex(pair[0])), None, Some(&token)).await;
    assert_eq!(made.status(), StatusCode::OK);
    let animation = s.items(&token, "/Genres?SearchTerm=Animation").await[0]["Id"].as_str().unwrap().to_owned();
    let (shows, cinema) = (hex(s.library), hex(cinema));
    let (first, bluey) = (hex(pair[0]), hex(bluey));
    let xylophone = "Magic Xylophone";
    for (asked, found) in [
        // What plays, wherever it is: a film or an episode, not a show.
        (format!("ParentId={cinema}&MediaTypes=Video"), &["First", "Second"][..]),
        (format!("ParentId={cinema}&MediaTypes=Audio"), &[]),
        (format!("ParentId={shows}&MediaTypes=Video"), &[]),
        (format!("ParentId={shows}&MediaTypes=Unknown"), &["Bluey", "Severance"]),
        (format!("ParentId={shows}&MediaTypes=nonsense"), &["Bluey", "Severance"]),
        (format!("ParentId={shows}&MediaTypes=Video&IncludeItemTypes=Series&Recursive=true"), &[]),
        // A genre and a folder played, as its player asks for them.
        (format!("GenreIds={animation}&Recursive=true&MediaTypes=Video&SortBy=SortName"), &[xylophone]),
        (format!("ParentId={animation}&Recursive=true&MediaTypes=Audio,Video"), &[xylophone]),
        (format!("ParentId={animation}&Recursive=true"), &["Bluey"]),
        (format!("ParentId={bluey}&Recursive=true&MediaTypes=Audio,Video&Filters=IsNotFolder"), &[xylophone]),
        (format!("ParentId={bluey}&MediaTypes=Unknown"), &["Season 1"]),
        (format!("ParentId={series}&MediaTypes=Audio&Recursive=true"), &[]),
        // Those named.
        (format!("Ids={first},{bluey}&MediaTypes=Video"), &["First"]),
        (format!("Ids={first},{bluey}&MediaTypes=Unknown"), &["Bluey"]),
        // Its search's Videos, which has films and episodes elsewhere.
        ("Recursive=true&SearchTerm=i&MediaTypes=Video&ExcludeItemTypes=Movie,Episode,TvChannel".into(), &[]),
        ("Recursive=true&ExcludeItemTypes=Series".into(), &["First", "Second"]),
        ("Recursive=true&ExcludeItemTypes=Series&IncludeItemTypes=Series".into(), &["Bluey", "Severance"]),
        (format!("ParentId={shows}&SearchTerm=xylo&Recursive=true&MediaTypes=Video"), &[xylophone]),
        // Lists of lists.
        ("IncludeItemTypes=BoxSet,Playlist&Recursive=true".into(), &["The Films", "Mine"]),
        ("IncludeItemTypes=BoxSet,Playlist&Recursive=true&MediaTypes=Video".into(), &["Mine"]),
        ("IncludeItemTypes=BoxSet,Playlist&Recursive=true&MediaTypes=Audio".into(), &[]),
        // With no parent, it's a search of every library, as in Jellyfin 12.
        ("MediaTypes=Video&SearchTerm=First".into(), &["First"]),
        ("MediaTypes=Audio".into(), &[]),
        ("MediaTypes=Video,Unknown&SearchTerm=First".into(), &["First"]),
    ] {
        for uri in [format!("/Items?{asked}"), format!("/Users/{user}/Items?{asked}")] {
            let answer = s.get(&token, &uri).await;
            assert_eq!(names(answer["Items"].as_array().unwrap()), found, "{uri}");
            assert_eq!(answer["TotalRecordCount"], found.len(), "{uri}");
        }
    }
    // Past the end, each list says where it was asked from.
    for (uri, total) in [
        (format!("/Items?ParentId={cinema}&StartIndex=40"), 2),
        (format!("/Items?ParentId={cinema}&StartIndex=40&SortBy=Random"), 2),
        (format!("/Items?ParentId={cinema}&StartIndex=40&Genres=Western"), 0),
        (format!("/Items?ParentId={animation}&StartIndex=40&MediaTypes=Audio"), 0),
        ("/Items?IncludeItemTypes=TvChannel&SearchTerm=news&StartIndex=40".into(), 0),
        ("/Items?IncludeItemTypes=TvChannel&SearchTerm=news&MediaTypes=Audio&StartIndex=40".into(), 0),
        ("/LiveTv/Channels?StartIndex=40".into(), 0),
        ("/Genres?IncludeItemTypes=MusicAlbum&StartIndex=40".into(), 0),
        (format!("/Items?ParentId={bluey}&StartIndex=40"), 1),
        (format!("/Shows/{bluey}/Episodes?StartIndex=40"), 1),
        ("/Items?IncludeItemTypes=Playlist&StartIndex=40".into(), 1),
        ("/Genres?StartIndex=40".into(), 3),
        ("/Persons?SearchTerm=Dave&StartIndex=40".into(), 1),
    ] {
        assert_eq!(counts(&s.get(&token, &uri).await), (0, total, 40), "{uri}");
    }
    let far = format!("/Items?ParentId={cinema}&StartIndex=5000000000");
    assert_eq!(counts(&s.get(&token, &far).await), (0, 2, 5_000_000_000));
    // The filters of an older route, which takes it too.
    let years = async |asked: &str| s.get(&token, &format!("/Items/Filters?{asked}")).await["Years"].clone();
    assert_eq!(years("").await, json!([]));
    assert_eq!(years(&format!("ParentId={cinema}&MediaTypes=Video")).await, json!([2001, 2005]));
    assert_eq!(years(&format!("ParentId={cinema}&MediaTypes=Audio")).await, json!([]));
}

#[tokio::test]
async fn continue_watching_is_narrowed_before_its_paged() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let cinema = films(&s, 1001, "Cinema").await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    // Two episodes begun, then more films than a row of them holds.
    for episode in ["Half Loop", "Magic Xylophone"] {
        s.play(&token, &user, work(&s.db, "episode", episode).await, 330_000).await;
    }
    let mut tx = s.db.write().await.unwrap();
    let profile = Uuid::parse_str(&user).unwrap();
    for n in 0..60_u128 {
        let id = Uuid::from_u128(5000 + n);
        for sql in [
            "INSERT INTO works (id, kind, root_id, language, title, sort_title, origin, seq)
             VALUES (?1, 'movie', ?1, 'en', 'Film ' || ?3, 'film ' || ?3, 'provider', 0)",
            "INSERT INTO library_works (library_id, work_id, root_id, kind, copies, reachable, added)
             VALUES (?2, ?1, ?1, 'movie', 1, 1, 0)",
        ] {
            sqlx::query(sql).bind(id).bind(cinema).bind(n as i64).execute(&mut *tx).await.unwrap();
        }
        let sql = "INSERT INTO progress (profile_id, work_id, position, duration, updated, seq)
                   VALUES (?1, ?2, 600000, 1500000, ?3, 0)";
        // Long after the episodes, the last film the latest.
        let at = 1_900_000_000_000 + n as i64;
        sqlx::query(sql).bind(profile).bind(id).bind(at).execute(&mut *tx).await.unwrap();
    }
    tx.commit().await.unwrap();

    let row = async |asked: &str| {
        let answer = s.get(&token, &format!("/UserItems/Resume?{asked}")).await;
        let found: Vec<String> = names(answer["Items"].as_array().unwrap()).into_iter().map(str::to_owned).collect();
        (found, answer["TotalRecordCount"].as_i64().unwrap())
    };
    // A row's worth where no length is asked for.
    let (found, total) = row("").await;
    assert_eq!((found.len(), total), (50, 62));
    let shows = hex(s.library);
    let first = hex(season(&s.db, severance, 1).await);
    for (asked, found, total) in [
        ("limit=2".to_owned(), &["Film 59", "Film 58"][..], 62),
        // As Swiftfin pages it.
        ("startIndex=59&limit=2".into(), &["Film 0", "Magic Xylophone"], 62),
        ("startIndex=61&limit=20".into(), &["Half Loop"], 62),
        ("startIndex=80&limit=20".into(), &[], 62),
        ("limit=0".into(), &[], 62),
        ("includeItemTypes=Episode".into(), &["Magic Xylophone", "Half Loop"], 2),
        ("excludeItemTypes=Movie&limit=1".into(), &["Magic Xylophone"], 2),
        ("excludeItemTypes=Episode&limit=1".into(), &["Film 59"], 60),
        (format!("parentId={shows}"), &["Magic Xylophone", "Half Loop"], 2),
        // A show's own page, and a season's.
        (format!("parentId={}&limit=1", hex(severance)), &["Half Loop"], 1),
        (format!("parentId={first}&excludeItemTypes=Book"), &["Half Loop"], 1),
        (format!("parentId={}&includeItemTypes=Movie", hex(bluey)), &[], 0),
        (format!("parentId={}&limit=1&startIndex=1", hex(cinema)), &["Film 58"], 60),
        (format!("parentId={}", hex(Uuid::from_u128(5))), &[], 0),
    ] {
        let expected = (found.iter().map(|&name| name.to_owned()).collect::<Vec<_>>(), total);
        assert_eq!(row(&asked).await, expected, "{asked}");
    }

    // What its limits hide isn't there, nor counted: by a label, then by
    // the libraries it's given.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    assert_eq!(row("includeItemTypes=Episode").await, (vec!["Magic Xylophone".to_owned()], 1));
    assert_eq!(row(&format!("parentId={}", hex(severance))).await, (vec![], 0));
    limit(&s, &user, limits::Limits { libraries: Some(vec![cinema]), ..limits::Limits::default() }).await;
    assert_eq!(row("includeItemTypes=Episode").await, (vec![], 0));
    assert_eq!(row(&format!("parentId={shows}")).await, (vec![], 0));
    assert_eq!(row("startIndex=59").await, (vec!["Film 0".to_owned()], 60));
}

#[tokio::test]
async fn what_collections_and_playlists_hold_is_narrowed_and_their_shows_opened() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (severance, bluey) = (work(&s.db, "show", "Severance").await, work(&s.db, "show", "Bluey").await);
    let (loop_, special) = (work(&s.db, "episode", "Half Loop").await, work(&s.db, "episode", "Main Title").await);
    let pair = [film(&s, 90, "First", 2001).await, film(&s, 91, "Second", 2005).await];
    box_set_of(&s, 77, &pair).await;
    let made = async |uri: String| {
        let made = s.send(Method::POST, &uri, None, Some(&token)).await;
        assert_eq!(made.status(), StatusCode::OK, "{uri}");
        json(made).await["Id"].as_str().unwrap().to_owned()
    };
    let ids = |works: &[Uuid]| works.iter().map(|w| hex(*w)).collect::<Vec<_>>().join(",");
    let collection = made(format!("/Collections?name=Mixed&ids={}", ids(&[severance, pair[0], bluey, loop_]))).await;
    let playlist = made(format!("/Playlists?name=Mine&ids={}", ids(&[pair[0], severance, loop_, pair[0]]))).await;
    let set = hex(Uuid::from_u128(77));
    let whole = &["Severance", "First", "Bluey", "Half Loop"][..];
    // Severance's own run, its special last, Half Loop where the collection
    // has it, and its file of two episodes once.
    let plays = &["Good News About Hell", "In Perpetuity", "Main Title", "First", "Magic Xylophone", "Half Loop"][..];
    let of = |parent: &str, asked: &str| format!("/Items?ParentId={parent}&{asked}");
    for (uri, found) in [
        // Its page, and what it shows of each kind there.
        (of(&collection, ""), whole),
        (of(&collection, "Recursive=true"), whole),
        (of(&collection, "MediaTypes=nonsense&Recursive=true"), whole),
        (of(&collection, "IncludeItemTypes=Series"), &["Severance", "Bluey"]),
        (of(&collection, "IncludeItemTypes=Episode"), &["Half Loop"]),
        (of(&collection, "IncludeItemTypes=Person"), &[]),
        (of(&collection, "ExcludeItemTypes=Movie,Series"), &["Half Loop"]),
        (of(&collection, "ExcludeItemTypes=Movie&Recursive=true"), &["Severance", "Bluey", "Half Loop"]),
        (of(&collection, "MediaTypes=Video"), &["First", "Half Loop"]),
        (of(&collection, "MediaTypes=Unknown"), &["Severance", "Bluey"]),
        // Played, as jellyfin-web and its Android TV app ask.
        (of(&collection, "Filters=IsNotFolder&Recursive=true&MediaTypes=Audio,Video&Limit=300"), plays),
        (of(&collection, "Recursive=true&IncludeItemTypes=Episode,Movie,Video&IsMissing=false"), plays),
        (of(&collection, "Recursive=true&MediaTypes=Audio"), &[]),
        (of(&collection, "Recursive=true&MediaTypes=Video&IncludeItemTypes=Movie"), &["First"]),
        (of(&collection, "Recursive=true&MediaTypes=Video&ExcludeItemTypes=Episode"), &["First"]),
        (
            of(&collection, "Recursive=true&IncludeItemTypes=Series,Season"),
            &["Severance", "Season 1", "Specials", "Bluey", "Season 1"],
        ),
        (of(&set, "MediaTypes=Video&Recursive=true"), &["First", "Second"]),
        (of(&set, "IncludeItemTypes=Series"), &[]),
        (of(&playlist, "MediaTypes=Video"), &["First", "Half Loop", "First"]),
        (
            of(&playlist, "MediaTypes=Video&Recursive=true"),
            &["First", "Good News About Hell", "In Perpetuity", "Main Title", "Half Loop", "First"],
        ),
        // Its own route takes neither, as Jellyfin's doesn't.
        (format!("/Playlists/{playlist}/Items?MediaTypes=Audio"), &["First", "Severance", "Half Loop", "First"]),
    ] {
        let answer = s.get(&token, &uri).await;
        assert_eq!(names(answer["Items"].as_array().unwrap()), found, "{uri}");
        assert_eq!(answer["TotalRecordCount"], found.len(), "{uri}");
    }
    // Each page is of the whole, and says how many there are.
    let page = async |start: usize| {
        s.get(&token, &of(&collection, &format!("Recursive=true&MediaTypes=Video&StartIndex={start}&Limit=2"))).await
    };
    for start in [0, 2, 4] {
        let answer = page(start).await;
        assert_eq!(names(answer["Items"].as_array().unwrap()), plays[start..start + 2], "{start}");
        assert_eq!(counts(&answer), (2, 6, start as i64));
    }
    assert_eq!(counts(&page(40).await), (0, 6, 40));
    // An entry's episodes are its entry.
    let entries = s.items(&token, &of(&playlist, "MediaTypes=Video&Recursive=true")).await;
    let entry = |n: usize| entries[n]["PlaylistItemId"].as_str().unwrap();
    assert_eq!(entry(1), entry(3));
    assert_ne!(entry(0), entry(5), "one held twice");

    // A show held twice is listed twice, but opened once, where it's first:
    // what a list of one show over and over costs is the show's.
    let twice = made(format!("/Playlists?name=Twice&ids={}", ids(&[bluey, pair[0], bluey]))).await;
    for (asked, found) in [
        ("IncludeItemTypes=Series,Movie&Recursive=true", &["Bluey", "First", "Bluey"][..]),
        ("MediaTypes=Video&Recursive=true", &["Magic Xylophone", "First"]),
        ("IncludeItemTypes=Season&Recursive=true", &["Season 1"]),
    ] {
        let answer = s.get(&token, &of(&twice, asked)).await;
        assert_eq!(names(answer["Items"].as_array().unwrap()), found, "{asked}");
        assert_eq!(answer["TotalRecordCount"], found.len(), "{asked}");
    }

    // What the profile's limits hide of a show it holds isn't opened: an
    // episode with a hidden label, one in a library it isn't given, then
    // the show.
    let other = films(&s, 1001, "Other").await;
    let sql = "UPDATE library_works SET library_id = ?1 WHERE work_id IN (SELECT id FROM works WHERE title = 'In Perpetuity')";
    run(&s.db, sql, other).await;
    let label = "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')";
    run(&s.db, label, special).await;
    let seen = limits::Limits { libraries: Some(vec![s.library]), ..hiding("Gore") };
    limit(&s, &user, seen).await;
    let played = "Recursive=true&MediaTypes=Video";
    for (uri, found) in [
        (of(&collection, played), &["Good News About Hell", "First", "Magic Xylophone", "Half Loop"][..]),
        (of(&collection, "Recursive=true&IncludeItemTypes=Season"), &["Season 1", "Season 1"]),
        (of(&playlist, played), &["First", "Good News About Hell", "Half Loop", "First"]),
    ] {
        let answer = s.get(&token, &uri).await;
        assert_eq!(names(answer["Items"].as_array().unwrap()), found, "{uri}");
        assert_eq!(answer["TotalRecordCount"], found.len(), "{uri}");
    }
    run(&s.db, label, severance).await;
    for (uri, found) in [
        (of(&collection, played), &["First", "Magic Xylophone"][..]),
        (of(&collection, "IncludeItemTypes=Series"), &["Bluey"]),
        (of(&playlist, played), &["First", "First"]),
    ] {
        assert_eq!(names(&s.items(&token, &uri).await), found, "{uri}");
    }
}

/// With no parent, a filter makes `/Items` a search of every library, as
/// Jellyfin 12's `InternalItemsQuery.HasFilters` does.
#[tokio::test]
async fn a_filter_with_no_parent_searches_every_library() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let severance = work(&s.db, "show", "Severance").await;
    let film = film(&s, 90, "First", 2001).await;
    let kept = s.send(Method::POST, &format!("/UserFavoriteItems/{}", hex(severance)), None, Some(&token)).await;
    assert_eq!(kept.status(), StatusCode::OK);
    let all = &["Bluey", "First", "Severance"][..];
    let table = [
        ("IsFavorite=true".to_owned(), &["Severance"][..]),
        ("Filters=IsFavorite".into(), &["Severance"]),
        ("IsFavorite=false".into(), &["Bluey", "First"]),
        ("SearchTerm=bluey".into(), &["Bluey"]),
        ("NameStartsWith=s".into(), &["Severance"]),
        ("Genres=Animation".into(), &["Bluey"]),
        ("Years=2001".into(), &["First"]),
        ("IsPlayed=true".into(), &[]),
        ("IsMovie=true".into(), &["First"]),
        ("ExcludeItemTypes=Movie".into(), &["Bluey", "Severance"]),
        (format!("ExcludeItemIds={}", hex(film)), &["Bluey", "Severance"]),
        // Nothing here is missing but seasons and episodes.
        ("IsMissing=true".into(), &[]),
        ("IsMissing=false".into(), all),
        ("ExcludeItemTypes=Audio".into(), all),
        ("IsResumable=true".into(), &[]),
        ("IsUnaired=true".into(), &[]),
        ("SeriesStatus=Continuing".into(), &["Severance"]),
        ("Filters=IsFolder".into(), &["Bluey", "Severance"]),
        // Something no title here has.
        ("HasTrailer=true".into(), &[]),
        ("LocationTypes=Virtual".into(), &[]),
        ("HasTmdbId=true&MinWidth=9999".into(), &[]),
        // Its first value empty.
        ("Genres=&Genres=Animation".into(), &["Bluey"]),
    ];
    for (asked, found) in &table {
        for uri in [format!("/Items?{asked}"), format!("/Users/{user}/Items?{asked}&Recursive=false")] {
            let answer = s.get(&token, &uri).await;
            assert_eq!(&names(answer["Items"].as_array().unwrap()), found, "{uri}");
            assert_eq!(answer["TotalRecordCount"], found.len(), "{uri}");
        }
    }
    // What says only how a list is shown asks for the libraries, as an
    // app's home does.
    for asked in [
        "",
        "SortBy=SortName&SortOrder=Ascending&Fields=PrimaryImageAspectRatio,SortName&StartIndex=0&Limit=50",
        "EnableImages=true&ImageTypeLimit=1&EnableImageTypes=Primary,Backdrop&EnableUserData=false",
        "EnableTotalRecordCount=false&CollapseBoxSetItems=false&Recursive=false",
        "IsHidden=false&MaxOfficialRating=PG",
        "SearchTerm=&Filters=&IsFavorite=&Genres=&PersonIds=",
        "SearchTerm=%20",
    ] {
        for uri in [format!("/Items?{asked}"), format!("/Users/{user}/Items?{asked}")] {
            let listed = s.items(&token, &uri).await;
            assert_eq!(names(&listed), ["TV Shows"], "{uri}");
            assert_eq!(listed[0]["Type"], "CollectionFolder", "{uri}");
        }
    }

    // Never what the profile's limits hide, by a label or a library.
    run(&s.db, "INSERT INTO work_tags (work_id, kind, value) VALUES (?1, 'label', 'Gore')", severance).await;
    limit(&s, &user, hiding("Gore")).await;
    let hides = async |hidden: &[&str]| {
        for (asked, found) in &table {
            let left: Vec<&str> = found.iter().copied().filter(|name| !hidden.contains(name)).collect();
            assert_eq!(names(&s.items(&token, &format!("/Items?{asked}")).await), left, "{asked}");
        }
    };
    hides(&["Severance"]).await;
    let other = films(&s, 1001, "Other").await;
    limit(&s, &user, limits::Limits { libraries: Some(vec![other]), ..limits::Limits::default() }).await;
    hides(all).await;
}

/// Jellyfin's API document says `StartIndex` and `Limit` page these, but no
/// release of it does.
#[tokio::test]
async fn every_library_is_listed_whatever_page_is_asked_for() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    films(&s, 1001, "Cinema").await;
    films(&s, 1002, "Kids").await;
    for (asked, start) in [
        ("", 0),
        ("Limit=1", 0),
        ("Limit=0", 0),
        ("StartIndex=1&Limit=1", 1),
        ("EnableTotalRecordCount=false&Limit=1&StartIndex=1", 1),
        ("StartIndex=50", 50),
        ("Recursive=false&StartIndex=2&Limit=2", 2),
        ("MediaTypes=nonsense&Limit=1", 0),
    ] {
        for uri in [format!("/Items?{asked}"), format!("/Users/{user}/Items?{asked}")] {
            let answer = s.get(&token, &uri).await;
            assert_eq!(names(answer["Items"].as_array().unwrap()), ["TV Shows", "Cinema", "Kids"], "{uri}");
            assert_eq!(counts(&answer), (3, 3, start), "{uri}");
        }
    }
}

/// Jellyfin's app for Samsung's TVs (`jellyfin-tizen`) opens its own copy of
/// the web client from a file, whose requests name no origin, `null` or
/// `file://`. None is refused for that.
#[tokio::test]
async fn a_copy_opened_from_a_file_is_answered_whatever_origin_it_names() {
    let s = server().await;
    let episode = hex(work(&s.db, "episode", "Half Loop").await);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let served = tokio::spawn(axum::serve(listener, s.router.clone()).into_future());
    for (n, origin) in [None, Some("null"), Some("file://")].into_iter().enumerate() {
        let app = format!(
            r#"MediaBrowser Client="Jellyfin for Tizen", Device="Samsung Smart TV", DeviceId="tv-{n}", Version="12.4.0""#
        );
        let send = async |method: Method, uri: &str, token: Option<&str>, body: Value| {
            let authorization = token.map_or_else(|| app.clone(), |token| format!(r#"{app}, Token="{token}""#));
            let headers = [("authorization", authorization.as_str()), ("content-type", "application/json")];
            let body = if body.is_null() { Body::empty() } else { Body::from(body.to_string()) };
            let answer = s.answer_from(origin, method, uri, &headers, body).await;
            assert_eq!(answer.status(), StatusCode::OK, "{uri} from {origin:?}");
            answer
        };
        // The server found, and how it can be signed in to.
        for uri in ["/System/Info/Public", "/Branding/Configuration"] {
            any_origin_reads(uri, send(Method::GET, uri, None, Value::Null).await.headers());
        }
        let uri = "/QuickConnect/Enabled";
        closed_to_others(uri, send(Method::GET, uri, None, Value::Null).await.headers());
        let (uri, password) = ("/Users/AuthenticateByName", json!({ "Username": "sam", "Pw": PASSWORD }));
        let signed_in = send(Method::POST, uri, None, password).await;
        closed_to_others(uri, signed_in.headers());
        let signed_in = json(signed_in).await;
        let (token, user) = (signed_in["AccessToken"].as_str().unwrap(), signed_in["User"]["Id"].as_str().unwrap());
        // Its calls, the socket and a file.
        let uri = format!("/UserViews?userId={user}");
        any_origin_reads(&uri, send(Method::GET, &uri, Some(token), Value::Null).await.headers());
        let mut socket =
            format!("ws://{address}/socket?api_key={token}&deviceId=tv-{n}").into_client_request().unwrap();
        if let Some(origin) = origin {
            socket.headers_mut().insert("origin", origin.parse().unwrap());
        }
        let (_socket, answer) = tokio_tungstenite::connect_async(socket).await.unwrap();
        assert_eq!(answer.status(), StatusCode::SWITCHING_PROTOCOLS, "from {origin:?}");
        let playing = send(Method::POST, &format!("/Items/{episode}/PlaybackInfo"), Some(token), json!({})).await;
        let source = json(playing).await["MediaSources"][0]["Id"].as_str().unwrap().to_owned();
        let uri = format!("/Videos/{episode}/stream?static=true&mediaSourceId={source}&api_key={token}");
        any_origin_reads(&uri, send(Method::GET, &uri, None, Value::Null).await.headers());
    }
    served.abort();
}

#[tokio::test]
async fn display_preferences_replace_one_clients_view_across_sign_ins() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let profile = Uuid::parse_str(&user).unwrap();
    let cinema = films(&s, 1001, "Cinema").await;
    s.catalog.set_profile_libraries(profile, None, &[cinema]).await.unwrap();
    let path = format!("/DisplayPreferences/Movies+TV?userId={user}&Client=Player");
    let defaults = s.get(&token, &path).await;
    shapes::check("DisplayPreferencesDto", &defaults);
    assert_eq!(defaults["Id"], "Movies+TV");
    assert_eq!(defaults["Client"], "Player");
    assert_eq!(defaults["SortBy"], "SortName");
    assert_eq!(defaults["SortOrder"], "Ascending");
    assert_eq!(defaults["CustomPrefs"], json!({}));

    let prefs = json!({"homesection0":"resume", "name":"first", "Name":null});
    let body = json!({"Id":"other", "Client":"other", "sortBy":"DateCreated", "sortorder":"descending",
                      "customPrefs":prefs, "OrderedViews":[hex(cinema)], "MyMediaExcludes":[]});
    assert_eq!(s.send(Method::POST, &path, Some(body), Some(&token)).await.status(), StatusCode::NO_CONTENT);
    let (token, _) = s.sign_in().await;
    let saved = s.get(&token, "/DisplayPreferences/%4Dovies%2BTV?client=Player").await;
    shapes::check("DisplayPreferencesDto", &saved);
    assert_eq!(saved["Id"], defaults["Id"]);
    assert_eq!(saved["Client"], defaults["Client"]);
    assert_eq!(saved["SortBy"], "DateCreated");
    assert_eq!(saved["SortOrder"], "Descending");
    assert_eq!(saved["CustomPrefs"], prefs);
    assert!(s.catalog.profile_libraries(profile).await.unwrap().iter().any(|l| l.library.id == cinema && l.hidden));
    assert_eq!(s.get(&token, "/Users/Me").await["Configuration"]["OrderedViews"], json!([]));

    for other in ["movies+tv?client=Player", "Movies+TV?client=player", "other?client=other"] {
        let uri = format!("/DisplayPreferences/{other}");
        assert_eq!(s.get(&token, &uri).await["CustomPrefs"], json!({}));
        let change = json!({"CustomPrefs":{"name": other}});
        assert_eq!(s.send(Method::POST, &uri, Some(change), Some(&token)).await.status(), StatusCode::NO_CONTENT);
    }
    assert_eq!(s.get(&token, &path).await, saved);
    let change = json!({"CustomPrefs":{"name":"second"}});
    assert_eq!(s.send(Method::POST, &path, Some(change), Some(&token)).await.status(), StatusCode::NO_CONTENT);
    let mut replaced = defaults;
    replaced["CustomPrefs"] = json!({"name":"second"});
    assert_eq!(s.get(&token, &path).await, replaced);
}

#[tokio::test]
async fn invalid_display_preferences_leave_the_whole_previous_set_intact() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let path = "/DisplayPreferences/usersettings";
    let save = async |path: &str, body| s.send(Method::POST, path, Some(body), Some(&token)).await.status();
    let original = json!({"SortBy":"DateCreated", "SortOrder":"Descending", "CustomPrefs":{"a":"saved"}});
    assert_eq!(save(path, original).await, StatusCode::NO_CONTENT);
    let saved = s.get(&token, &format!("{path}?client=emby")).await;
    for bad in [
        json!(null),
        json!([]),
        json!({"SortBy":false}),
        json!({"SortBy":" "}),
        json!({"SortBy":"a".repeat(129)}),
        json!({"SortOrder":"sideways", "CustomPrefs":{"a":"lost"}}),
        json!({"SortOrder":1}),
        json!({"sortBy":"Name","SortBy":"SortName"}),
        json!({"CustomPrefs":null}),
        json!({"CustomPrefs":[]}),
        json!({"CustomPrefs":{"a":{}}}),
        json!({"CustomPrefs":{"": "x"}}),
        json!({"CustomPrefs":{"a\n":"x"}}),
        json!({"CustomPrefs":{"a".repeat(129):"x"}}),
        json!({"CustomPrefs":{"a":"x".repeat(4097)}}),
        json!({"CustomPrefs":(0..129).map(|n| (n.to_string(),"x")).collect::<std::collections::HashMap<_,_>>()}),
        json!({"CustomPrefs":(0..8).map(|n| (n.to_string(),"x".repeat(4096))).collect::<std::collections::HashMap<_,_>>()}),
        json!({"SortBy":"Name","Ignored":"x".repeat(256 * 1024)}),
    ] {
        assert_eq!(save(path, bad).await, StatusCode::BAD_REQUEST);
    }
    assert_eq!(s.send(Method::POST, path, None, Some(&token)).await.status(), StatusCode::BAD_REQUEST);
    for suffix in [
        "%00",
        "%FF",
        "?client=",
        "?client=emby&Client=x",
        "?client=emby%00",
        &"x".repeat(65),
        &format!("?client={}", "x".repeat(65)),
    ] {
        let bad = format!("{path}{suffix}");
        assert_eq!(status(&s, &token, &bad).await, StatusCode::BAD_REQUEST);
        assert_eq!(save(&bad, json!({})).await, StatusCode::BAD_REQUEST);
    }
    let bad = format!("{path}?userId={user}&UserId=invalid");
    assert_eq!(save(&bad, json!({})).await, StatusCode::NOT_FOUND);
    for method in [Method::GET, Method::POST] {
        assert_eq!(s.send(method, path, Some(json!({})), None).await.status(), StatusCode::UNAUTHORIZED);
    }
    assert_eq!(s.get(&token, path).await, saved);
}

#[tokio::test]
async fn display_preferences_limit_new_keys_but_allow_replacement_and_reset() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let path = |n| format!("/DisplayPreferences/{n}?client=app{n}");
    let save = async |n, body| s.send(Method::POST, &path(n), Some(body), Some(&token)).await.status();
    for n in 0..256 {
        assert_eq!(save(n, json!({"SortBy":"DateCreated"})).await, StatusCode::NO_CONTENT);
    }
    assert_eq!(save(256, json!({"SortBy":"Name"})).await, StatusCode::BAD_REQUEST);
    assert_eq!(s.get(&token, &path(256)).await["SortBy"], "SortName");
    assert_eq!(s.get(&token, &path(0)).await["SortBy"], "DateCreated");
    assert_eq!(save(0, json!({"SortBy":"Name"})).await, StatusCode::NO_CONTENT);
    assert_eq!(s.get(&token, &path(0)).await["SortBy"], "Name");
    assert_eq!(save(0, json!({})).await, StatusCode::NO_CONTENT);
    assert_eq!(s.get(&token, &path(0)).await["SortBy"], "SortName");
    assert_eq!(save(256, json!({"SortBy":"Name"})).await, StatusCode::NO_CONTENT);
}
