//! What a show's page is told of its folder and dates, and what of its
//! episodes a guest star's page lists.

use super::following::{MEMBER, hide_third_episode, household};
use super::*;

/// Adds an episode of a show no provider has, at `path`.
async fn unmatched(s: &Server, title: &str, path: &str, n: u8) -> Uuid {
    let (mut part, mut guess) = Server::episode_file(title, 1, &[1], n);
    part.file.path = path.into();
    let name = scan::episodes::parse_episode(path, 2027);
    let episode = guess.episode.as_mut().unwrap();
    (episode.show_folder, episode.folder) = (name.show_folder, name.folder);
    s.catalog.add_copy(s.location, vec![part], &guess).await.unwrap();
    s.work("show", title).await
}

#[tokio::test]
async fn a_show_not_matched_has_its_folder() {
    let s = server().await;
    let folder = async |show: Uuid| s.get(&format!("/api/v1/shows/{show}")).await.get("folder").cloned();
    let seasons = unmatched(&s, "Kestrel", "Kestrel [north]/Season 1/Kestrel S01E01.mkv", 20).await;
    assert_eq!(folder(seasons).await, Some(json!("/shows/Kestrel [north]")), "never its season's");
    let flat = unmatched(&s, "Orchard", "Orchard/Orchard S01E01.mkv", 21).await;
    assert_eq!(folder(flat).await, Some(json!("/shows/Orchard")));
    // Without a folder of its own, the location is the show.
    let straight = unmatched(&s, "Lantern", "Season 1/Lantern S01E01.mkv", 22).await;
    assert_eq!(folder(straight).await, Some(json!("/shows")));

    // One matched may have several: it's named by its title.
    assert_eq!(folder(s.work("show", "Severance").await).await, None);
}

#[tokio::test]
async fn a_shows_folder_is_for_administrators() {
    let s = server_as(MEMBER).await;
    let show = unmatched(&s, "Kestrel", "Kestrel/Season 1/Kestrel S01E01.mkv", 20).await;
    let detail = s.get(&format!("/api/v1/shows/{show}")).await;
    assert_eq!(detail["origin"], "unidentified");
    assert_eq!(detail.get("folder"), None);
}

#[tokio::test]
async fn a_shows_first_aired_is_its_own_date() {
    let s = server().await;
    let show = s.work("show", "Severance").await;
    let (page, fields) = (format!("/api/v1/shows/{show}"), format!("/api/v1/works/{show}/fields"));
    let edit = async |body: Value| {
        let answer = s.send(Method::PATCH, &fields, Some(body)).await;
        assert_eq!(answer.status(), StatusCode::OK);
    };
    edit(json!({ "set": { "date": "2022-02-11" } })).await;
    assert_eq!(s.get(&page).await["first_aired"], "2022-02-11");
    // Without one, its first episode's, specials aside.
    edit(json!({ "set": { "date": null } })).await;
    assert_eq!(s.get(&page).await["first_aired"], "2022-02-18");
}

/// A guest star's page lists the episodes the profile sees, never one
/// hidden from it.
#[tokio::test]
async fn a_guest_star_has_the_episodes_the_profile_sees() {
    let s = household().await;
    s.add("Severance", 1, &[3], 5).await;
    let show = s.work("show", "Severance").await;
    let guest = Uuid::from_u128(77);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query(
        "INSERT INTO people (id, name, sort_name, language, seq) VALUES (?1, 'Maren Oyelaran', 'Oyelaran', 'en', 1)",
    )
    .bind(guest)
    .execute(&mut *tx)
    .await
    .unwrap();
    sqlx::query(
        "INSERT INTO credits (work_id, person_id, role, character, position, source)
         SELECT id, ?1, 'guest', 'Ines Calloway', 0, 'provider' FROM works
         WHERE title IN ('Half Loop', 'In Perpetuity')",
    )
    .bind(guest)
    .execute(&mut *tx)
    .await
    .unwrap();
    tx.commit().await.unwrap();
    let titles = async || -> Vec<String> {
        let person = s.get(&format!("/api/v1/people/{guest}")).await;
        let works = person["works"].as_array().unwrap().clone();
        for work in &works {
            assert_eq!(work["roles"], json!([{ "role": "guest", "character": "Ines Calloway" }]));
            assert_eq!(work["work"]["episode"]["show"], show.to_string());
            assert_eq!(work["work"]["episode"]["show_title"], "Severance");
        }
        works.iter().map(|w| w["work"]["title"].as_str().unwrap().to_owned()).collect()
    };
    assert_eq!(titles().await, ["In Perpetuity", "Half Loop"]);
    hide_third_episode(&s).await;
    assert_eq!(titles().await, ["Half Loop"]);
}

/// The country an age rating is for goes with it: the provider's as it gave
/// it, and the server's for one typed, which is what it's read by.
#[tokio::test]
async fn a_rating_to_edit_says_the_country_its_for() {
    let s = server().await;
    let fields = format!("/api/v1/works/{}/fields", s.work("show", "Severance").await);
    let rating = |answer: &Value| {
        let all = answer["fields"].as_array().unwrap();
        assert!(all.iter().all(|f| f["field"] == "content_rating" || f.get("country").is_none()), "{answer}");
        all.iter().find(|f| f["field"] == "content_rating").unwrap().clone()
    };
    let given = rating(&s.get(&fields).await);
    assert_eq!((&given["value"], &given["country"]), (&json!("TV-MA"), &json!("US")));

    s.catalog.set_defaults(None, Some("GB")).await.unwrap();
    let edited = async |to: Value| {
        rating(&json(s.send(Method::PATCH, &fields, Some(json!({ "set": { "content_rating": to } }))).await).await)
    };
    let typed = edited(json!("15")).await;
    assert_eq!((&typed["source"], &typed["country"]), (&json!("owner"), &json!("GB")));
    assert_eq!((&typed["replaced"]["value"], &typed["replaced"]["country"]), (&json!("TV-MA"), &json!("US")));
    // None typed is for no country, and one whose country isn't known says none.
    assert_eq!(edited(Value::Null).await.get("country"), None);
    let mut tx = s.db.write().await.unwrap();
    sqlx::query("UPDATE works SET rating_country = NULL, content_rating = 'M', field_sources = '{}'")
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();
    assert_eq!(rating(&s.get(&fields).await).get("country"), None);
}
