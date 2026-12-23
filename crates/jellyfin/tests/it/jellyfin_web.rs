//! The calls of Jellyfin's web client that other apps don't make, as its
//! pages make them: genres and studios, where a title is and what it's in,
//! what plays before it, and the settings it saves (specs/jellyfin.md).

#![allow(clippy::unwrap_used)]

use axum::http::{Method, StatusCode};
use serde_json::{Value, json};
use uuid::Uuid;

use crate::shapes;
use crate::swiftfin::{
    Server, box_set_of, check_item, film, hex, hiding, json, limit, names, run, season, server, work,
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
        ("ParentId=00000000000000000000000000000077", vec![]),
        ("IsFavorite=true", vec![]),
        ("Filters=IsFavorite", vec![]),
        ("Filters=Dislikes", vec![]),
    ] {
        assert_eq!(names(&s.items(&token, &format!("/Genres?{asked}")).await), found, "{asked}");
    }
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
    assert!(!names(&s.items(&token, "/Genres").await).contains(&"Drama"));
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
    assert!(ancestors(Uuid::from_u128(5)).await.is_empty());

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
    assert!(ancestors(severance).await.is_empty());
    assert!(ancestors(episode).await.is_empty());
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
