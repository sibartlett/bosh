use super::*;

const MINE: &str = "/Moonfin/UserRatings/Mine";

async fn get(s: &Server, actor: &str, path: &str) -> Value {
    let response = s.app(Method::GET, path, None, actor).await;
    assert_eq!(response.status(), 200, "{path}");
    json(response).await
}

async fn post(s: &Server, actor: &str, path: &str, body: Value, status: u16) {
    assert_eq!(s.app(Method::POST, path, Some(body), actor).await.status(), status);
}

async fn collection(s: &Server, owner: &str, name: &str, ids: &str) -> String {
    let path = format!("/Collections?name={name}&ids={ids}");
    let response = s.app(Method::POST, &path, None, owner).await;
    assert_eq!(response.status(), 200);
    json(response).await["Id"].as_str().unwrap().to_owned()
}

#[tokio::test]
async fn mine_matches_native_and_jellyfin_ratings_including_zero() {
    let s = server().await;
    let (token, user) = s.sign_in().await;
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    let profile = Uuid::parse_str(&user).unwrap();
    let rating = format!("/UserItems/{}/Rating", s.id());
    let data = format!("/UserItems/{}/UserData", s.id());
    assert_eq!(get(&s, &token, MINE).await, json!({"Items":[]}));
    s.catalog.set_rating(profile, s.work, Some(8)).await.unwrap();
    assert_eq!(get(&s, &token, MINE).await["Items"][0]["Rating"], 8.0);
    for (score, likes) in [(0.0, false), (6.49, false), (6.5, true), (10.0, true)] {
        post(&s, &token, &data, json!({"Rating":score}), 200).await;
        let expected = json!({"Items":[{"ItemId":s.id(),"Rating":score,"Likes":likes}]});
        assert_eq!(get(&s, &token, MINE).await, expected);
    }
    assert_eq!(get(&s, &theirs, MINE).await, json!({"Items":[]}));
    assert_eq!(s.app(Method::GET, &format!("{MINE}?userId={user}&USERID={guest}"), None, &token).await.status(), 404);
    for (likes, score) in [(false, 1.0), (true, 10.0)] {
        let path = format!("{rating}?likes={likes}");
        assert_eq!(s.app(Method::POST, &path, None, &theirs).await.status(), 200);
        assert_eq!(get(&s, &theirs, MINE).await["Items"][0]["Rating"], score);
    }
    assert_eq!(s.app(Method::DELETE, &rating, None, &theirs).await.status(), 200);
    assert_eq!(get(&s, &theirs, MINE).await, json!({"Items":[]}));
    assert_eq!(get(&s, &token, MINE).await["Items"][0]["Rating"], 10.0);
}

#[tokio::test]
async fn orders_are_private_and_follow_current_membership_and_limits() {
    let s = server_with_files(&["Alpha (2025).mp4", "Beta (2026).mp4", "Gamma (2027).mp4"], true).await;
    let (token, user) = s.sign_in().await;
    let (guest, theirs) = guest_sign_in(&s, &user).await;
    let films = get(&s, &token, "/Items?Recursive=true&IncludeItemTypes=Movie").await;
    assert_eq!(films["TotalRecordCount"], 3);
    let id = |n: usize| films["Items"][n]["Id"].as_str().unwrap();
    let (a, b, c) = (id(0), id(1), id(2));
    let list = collection(&s, &token, "Audit", &format!("{a},{b}")).await;
    let path = format!("/Moonfin/Collections/{list}/Order");
    let shared = format!("/Items?ParentId={list}");
    let before = get(&s, &token, &shared).await;
    post(&s, &theirs, &path, json!([b, a]), 204).await;
    assert_eq!(get(&s, &token, &path).await, json!([]));
    post(&s, &token, &path, json!([a]), 204).await;
    assert_eq!(get(&s, &theirs, &path).await, json!([b, a]));
    assert_eq!(get(&s, &token, &shared).await, before);
    post(&s, &token, &format!("{path}?UserId={guest}"), json!([]), 404).await;
    assert_eq!(s.app(Method::GET, &format!("{path}?UserId={guest}"), None, &token).await.status(), 404);
    post(&s, &theirs, &path, json!([b, c]), 404).await;
    let add = format!("/Collections/{list}/Items?ids={c}");
    assert_eq!(s.app(Method::POST, &add, None, &token).await.status(), 204);
    assert_eq!(get(&s, &theirs, &path).await, json!([b, a]));
    post(&s, &theirs, &path, json!([c, b, a]), 204).await;
    let remove = format!("/Collections/{list}/Items?ids={b}");
    assert_eq!(s.app(Method::DELETE, &remove, None, &token).await.status(), 204);
    assert_eq!(get(&s, &theirs, &path).await, json!([c, a]));
    post(&s, &theirs, &path, json!([b]), 404).await;
    let a_id = Uuid::parse_str(a).unwrap();
    s.catalog.set_rating(guest, a_id, Some(9)).await.unwrap();
    s.catalog.set_work_labels(a_id, &["private".into()]).await.unwrap();
    s.limits.set(guest, limits::Limits { hidden: vec!["private".into()], ..Default::default() }).await.unwrap();
    assert_eq!(get(&s, &theirs, MINE).await, json!({"Items":[]}));
    assert_eq!(get(&s, &theirs, &path).await, json!([c]));
    let hidden = collection(&s, &token, "Hidden", a).await;
    let hidden_path = format!("/Moonfin/Collections/{hidden}/Order");
    assert_eq!(s.app(Method::GET, &hidden_path, None, &theirs).await.status(), 404);
    post(&s, &theirs, &hidden_path, json!([]), 404).await;
    post(&s, &theirs, &path, json!([a, c]), 404).await;
    assert_eq!(get(&s, &token, &path).await, json!([a]));
    s.limits.set(guest, limits::Limits { libraries: Some(vec![]), ..Default::default() }).await.unwrap();
    assert_eq!(get(&s, &theirs, MINE).await, json!({"Items":[]}));
    assert_eq!(s.app(Method::GET, &path, None, &theirs).await.status(), 404);
    post(&s, &theirs, &path, json!([]), 404).await;
    s.limits.set(guest, limits::Limits::default()).await.unwrap();
    assert_eq!(get(&s, &theirs, MINE).await["Items"][0]["ItemId"], a);
    assert_eq!(get(&s, &theirs, &path).await, json!([c, a]));
    post(&s, &theirs, &path, json!([]), 204).await;
    assert_eq!(get(&s, &theirs, &path).await, json!([]));
    assert_eq!(get(&s, &token, &path).await, json!([a]));
}

#[tokio::test]
async fn invalid_replacements_leave_the_saved_order_intact() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let list = collection(&s, &token, "Audit", &s.id()).await;
    let path = format!("/Moonfin/Collections/{list}/Order");
    post(&s, &token, &path, json!([s.work]), 204).await;
    for bad in [json!({}), json!([null]), json!([""]), json!(["bad"]), json!([s.work, s.id()])] {
        post(&s, &token, &path, bad, 400).await;
    }
    post(&s, &token, &path, json!([Uuid::nil()]), 404).await;
    post(&s, &token, &path, json!(vec![s.id(); 5001]), 413).await;
    post(&s, &token, &path, json!(["a".repeat(256 * 1024)]), 413).await;
    assert_eq!(s.app(Method::POST, &path, None, &token).await.status(), 415);
    for id in ["bad", &Uuid::nil().to_string()] {
        let missing = format!("/Moonfin/Collections/{id}/Order");
        assert_eq!(s.app(Method::GET, &missing, None, &token).await.status(), 404);
        post(&s, &token, &missing, json!([]), 404).await;
    }
    assert_eq!(get(&s, &token, &path).await, json!([s.id()]));
    let profile = s.accounts.jellyfin_token(&token).await.unwrap().unwrap().profile;
    let list = Uuid::parse_str(&list).unwrap();
    s.catalog.remove_collection(list).await.unwrap();
    assert!(s.catalog.personal_collection_order(profile, list).await.unwrap().is_empty());
}

#[tokio::test]
async fn logout_before_the_last_byte_prevents_a_late_save() {
    let s = server().await;
    let (token, _) = s.sign_in().await;
    let list = collection(&s, &token, "Audit", &s.id()).await;
    let path = format!("/Moonfin/Collections/{list}/Order");
    post(&s, &token, &path, json!([s.id()]), 204).await;
    let (started, reading) = tokio::sync::oneshot::channel();
    let (finish, end) = tokio::sync::oneshot::channel();
    let body = futures_util::stream::once(async move {
        started.send(()).unwrap();
        end.await.unwrap();
        Ok::<_, std::io::Error>(bytes::Bytes::from_static(b"[]"))
    });
    let request = Request::post(&path)
        .header("x-emby-token", &token)
        .header("content-type", "application/json")
        .body(Body::from_stream(body))
        .unwrap();
    let saving = tokio::spawn(s.router.clone().oneshot(request));
    reading.await.unwrap();
    assert_eq!(s.app(Method::POST, "/Sessions/Logout", None, &token).await.status(), 204);
    finish.send(()).unwrap();
    assert_eq!(saving.await.unwrap().unwrap().status(), 401);
    for actor in ["", &token] {
        for uri in [MINE, &path] {
            assert_eq!(s.app(Method::GET, uri, None, actor).await.status(), 401);
        }
        post(&s, actor, &path, json!([]), 401).await;
    }
    let (again, _) = s.sign_in().await;
    assert_eq!(get(&s, &again, &path).await, json!([s.id()]));
}

#[tokio::test]
async fn a_series_expands_only_to_the_episodes_in_the_recursive_listing() {
    use crate::swiftfin::{hex, hiding, limit, server, work};

    let s = server().await;
    let (token, user) = s.sign_in().await;
    let show = work(&s.db, "show", "Severance").await;
    let path = format!("/Collections?name=Audit&ids={show}");
    let list = crate::list_queries::made(&s, &token, &path).await;
    let order = format!("/Moonfin/Collections/{list}/Order");
    let first = work(&s.db, "episode", "Good News About Hell").await;
    let second = work(&s.db, "episode", "Half Loop").await;
    let saved = json!([hex(second), hex(first)]);
    assert_eq!(s.send(Method::POST, &order, Some(saved.clone()), Some(&token)).await.status(), 204);
    assert_eq!(s.get(&token, &order).await, saved);
    // A double file's second half, a missing episode and another show's episode.
    for title in ["The You You Are", "The Grim Barbarity", "Magic Xylophone"] {
        let bad = work(&s.db, "episode", title).await;
        assert_eq!(s.send(Method::POST, &order, Some(json!([bad])), Some(&token)).await.status(), 404);
    }
    s.catalog.set_work_labels(first, &["private".into()]).await.unwrap();
    limit(&s, &user, hiding("private")).await;
    assert_eq!(s.get(&token, &order).await, json!([hex(second)]));
    assert_eq!(s.send(Method::POST, &order, Some(saved), Some(&token)).await.status(), 404);
}
