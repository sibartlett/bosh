use api::testing::sso::*;
use axum::http::{HeaderMap, HeaderValue, header};

#[test]
fn the_host_is_compared_with_the_saved_address() {
    let direct = proxies::Client::default();
    let mut headers = HeaderMap::new();
    headers.insert(header::HOST, HeaderValue::from_static("bosh.example"));
    assert!(at_saved_address(&headers, &direct, "https://bosh.example"));
    headers.insert(header::HOST, HeaderValue::from_static("BOSH.example:443"));
    assert!(at_saved_address(&headers, &direct, "https://bosh.example"));
    headers.insert(header::HOST, HeaderValue::from_static("192.168.1.5:2674"));
    assert!(!at_saved_address(&headers, &direct, "https://bosh.example"));
    assert!(at_saved_address(&headers, &direct, "http://192.168.1.5:2674"));
    // Behind a named proxy that rewrites `Host`: the host it forwards.
    let proxied = proxies::Client { host: Some("bosh.example".to_owned()), ..proxies::Client::default() };
    assert!(at_saved_address(&headers, &proxied, "https://bosh.example"));
}

#[test]
fn a_start_comes_from_a_page_at_the_saved_address() {
    let mut headers = HeaderMap::new();
    assert!(!from_saved_address(&headers, "https://bosh.example"), "no Origin");
    headers.insert(header::ORIGIN, HeaderValue::from_static("https://bosh.example"));
    assert!(from_saved_address(&headers, "https://bosh.example/bosh"));
    headers.insert(header::ORIGIN, HeaderValue::from_static("http://bosh.example"));
    assert!(!from_saved_address(&headers, "https://bosh.example"));
}

#[test]
fn only_a_page_followed_starts_a_sign_in() {
    let with = |pairs: &[(&'static str, &'static str)]| {
        let mut headers = HeaderMap::new();
        for (name, value) in pairs {
            headers.insert(*name, HeaderValue::from_static(value));
        }
        followed_as_a_page(&headers)
    };
    assert!(with(&[]), "a browser that sends none");
    assert!(with(&[("sec-fetch-dest", "document"), ("sec-fetch-mode", "navigate"), ("sec-fetch-site", "cross-site")]));
    assert!(!with(&[("sec-fetch-dest", "image"), ("sec-fetch-mode", "no-cors")]));
    assert!(!with(&[("sec-fetch-dest", "iframe"), ("sec-fetch-mode", "navigate")]));
    assert!(!with(&[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "cors"), ("sec-fetch-site", "cross-site")]));
    // The service worker's fetch again of a navigation.
    assert!(with(&[("sec-fetch-dest", "empty"), ("sec-fetch-mode", "same-origin"), ("sec-fetch-site", "same-origin")]));
}

#[test]
fn the_flow_cookie_is_host_only_and_secure_on_https() {
    let cookie = flow_cookie(&"a".repeat(64), true);
    let cookie = cookie.to_str().unwrap();
    assert!(cookie.starts_with("__Host-bosh_sso=") && cookie.contains("; Path=/;") && cookie.ends_with("; Secure"));
    let mut headers = HeaderMap::new();
    headers.insert(header::COOKIE, HeaderValue::from_str(&format!("bosh_sso={}", "b".repeat(64))).unwrap());
    let binding = flow_binding(&headers);
    assert_eq!((binding.secure, binding.plain), (None, Some("b".repeat(64).as_str())));
    headers.insert(header::COOKIE, HeaderValue::from_static("bosh_sso=short"));
    assert_eq!(flow_binding(&headers).plain, None);
}

#[test]
fn an_outcome_joins_the_return_addresss_query() {
    assert_eq!(with_outcome("/account/sign-in", "linked"), "/account/sign-in?sso=linked");
    assert_eq!(with_outcome("/invite/X?a=1", "join"), "/invite/X?a=1&sso=join");
}
