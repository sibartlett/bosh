use std::borrow::Cow;
use std::collections::HashMap;

use api::testing::web::{Asset, Files, POLICY, ROBOTS, WORKER, answer, is_file};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::Response;

use super::accepting;

struct List(HashMap<&'static str, &'static str>);

impl Files for List {
    fn get(&self, path: &str) -> Option<Asset> {
        self.0.get(path).map(|text| Asset {
            bytes: Cow::Borrowed(text.as_bytes()),
            etag: format!("\"{}\"", text.len()),
            mime: if path.ends_with(".html") { "text/html" } else { "text/javascript" }.to_owned(),
        })
    }
}

fn built() -> List {
    List(HashMap::from([("index.html", "<!doctype html>"), ("assets/app-1a2b.js", "console.log(1)")]))
}

fn get(files: &impl Files, path: &str) -> Response {
    answer(files, &Method::GET, path, &HeaderMap::new())
}

#[test]
fn the_theme_script_is_a_file_the_policy_allows() {
    // The policy allows no inline script, so the page loads the theme
    // as a file of its own, in its head, before anything is drawn.
    let page = include_str!("../../../../../web/index.html");
    let head = page.split("</head>").next().unwrap_or_default();
    assert!(head.contains(r#"<script src="/theme.js"></script>"#));
    assert!(!page.contains("<script>"), "no inline script");
    assert!(POLICY.contains("script-src 'self';"));
    assert!(include_str!("../../../../../web/public/theme.js").contains("bosh-theme"));
    assert!(is_file("theme.js"));

    let files = List(HashMap::from([("index.html", "<!doctype html>"), ("theme.js", "(() => {})();")]));
    let script = get(&files, "/theme.js");
    assert_eq!(script.status(), StatusCode::OK);
    assert_eq!(script.headers()[header::CONTENT_TYPE], "text/javascript");
    // Not named by its contents, so asked about each time.
    assert_eq!(script.headers()[header::CACHE_CONTROL], "no-cache");
    assert!(script.headers().get(header::CONTENT_SECURITY_POLICY).is_none());
}

#[test]
fn crawlers_may_look_but_not_list() {
    let page = include_str!("../../../../../web/index.html");
    assert!(page.contains(r#"<meta name="robots" content="noindex, nofollow" />"#));

    // The server's own: there even in a build without the client.
    let answer = get(&List(HashMap::new()), "/robots.txt");
    assert_eq!(answer.status(), StatusCode::OK);
    assert_eq!(answer.headers()[header::CONTENT_TYPE], "text/plain; charset=utf-8");
    assert_eq!(ROBOTS, "User-agent: *\nDisallow:\n");
}

#[test]
fn the_page_is_served_at_every_address_of_the_client() {
    for path in ["/", "/sign-in", "/libraries/abc"] {
        let page = get(&built(), path);
        assert_eq!(page.status(), StatusCode::OK, "{path}");
        assert_eq!(page.headers()[header::CONTENT_TYPE], "text/html");
        assert_eq!(page.headers()[header::CACHE_CONTROL], "no-cache");
        assert!(page.headers()[header::CONTENT_SECURITY_POLICY].to_str().unwrap().contains("script-src 'self'"));
    }
}

#[test]
fn the_service_worker_is_asked_about_each_time_under_the_policy() {
    assert!(is_file(WORKER));
    let files = List(HashMap::from([("index.html", "<!doctype html>"), (WORKER, "self.addEventListener();")]));
    let worker = get(&files, "/sw.js");
    assert_eq!(worker.status(), StatusCode::OK);
    assert_eq!(worker.headers()[header::CONTENT_TYPE], "text/javascript");
    // Never kept by the browser, so a new build's worker is found.
    assert_eq!(worker.headers()[header::CACHE_CONTROL], "no-cache");
    // Its own fetches held to the server, as the page's are.
    assert_eq!(worker.headers()[header::CONTENT_SECURITY_POLICY], POLICY);
    // Without a build, there's no worker: not the page in its place.
    assert_eq!(get(&built(), "/sw.js").status(), StatusCode::NOT_FOUND);
}

#[test]
fn built_files_are_kept_and_missing_ones_are_missing() {
    let script = get(&built(), "/assets/app-1a2b.js");
    assert_eq!(script.status(), StatusCode::OK);
    assert!(script.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));
    assert!(script.headers().get(header::CONTENT_SECURITY_POLICY).is_none());
    assert_eq!(get(&built(), "/assets/gone-9z.js").status(), StatusCode::NOT_FOUND);
    assert_eq!(get(&built(), "/favicon.ico").status(), StatusCode::NOT_FOUND);
    assert_eq!(get(&built(), "/people/J.K. Simmons").status(), StatusCode::OK, "an address with a dot is the client's");
}

#[test]
fn nothing_outside_the_folder_is_reached() {
    for path in ["/../Cargo.toml", "/assets/../../secret.key", "/assets//x.js", "/a\\..\\b.js", "/C:/Windows/win.ini"] {
        let answer = get(&built(), path);
        assert_ne!(answer.headers().get(header::CONTENT_TYPE).map(|t| t.to_str().unwrap()), Some("text/javascript"));
    }
}

#[test]
fn an_unchanged_file_isnt_sent_again() {
    let mut headers = HeaderMap::new();
    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"14\""));
    assert_eq!(answer(&built(), &Method::GET, "/assets/app-1a2b.js", &headers).status(), StatusCode::NOT_MODIFIED);
}

fn compressed() -> List {
    List(HashMap::from([
        ("index.html", "<!doctype html>"),
        ("assets/app-1a2b.js", "console.log(1)"),
        ("assets/app-1a2b.js.br", "brotli bytes"),
        ("assets/app-1a2b.js.gz", "gzip bytes"),
    ]))
}

async fn body(response: Response) -> String {
    let bytes = axum::body::to_bytes(response.into_body(), usize::MAX).await.unwrap();
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[tokio::test]
async fn files_built_compressed_go_in_the_coding_asked_for() {
    let files = compressed();
    let path = "/assets/app-1a2b.js";
    let br = answer(&files, &Method::GET, path, &accepting("gzip, deflate, br"));
    assert_eq!(br.headers()[header::CONTENT_ENCODING], "br");
    assert_eq!(br.headers()[header::CONTENT_TYPE], "text/javascript", "the file's own type");
    assert_eq!(br.headers()[header::VARY], "accept-encoding");
    assert_eq!(br.headers()[header::ETAG], "\"14-br\"");
    assert!(br.headers()[header::CACHE_CONTROL].to_str().unwrap().contains("immutable"));
    assert_eq!(body(br).await, "brotli bytes");

    let gz = answer(&files, &Method::GET, path, &accepting("gzip"));
    assert_eq!(gz.headers()[header::CONTENT_ENCODING], "gzip");
    assert_eq!(gz.headers()[header::ETAG], "\"14-gzip\"");
    assert_eq!(body(gz).await, "gzip bytes");

    let plain = answer(&files, &Method::GET, path, &HeaderMap::new());
    assert!(plain.headers().get(header::CONTENT_ENCODING).is_none());
    assert_eq!(plain.headers()[header::VARY], "accept-encoding", "a cache keeps each apart");
    assert_eq!(plain.headers()[header::ETAG], "\"14\"");
    assert_eq!(body(plain).await, "console.log(1)");

    // The page has none built here: no `Vary`.
    let page = answer(&files, &Method::GET, "/", &accepting("br"));
    assert!(page.headers().get(header::CONTENT_ENCODING).is_none());
    assert!(page.headers().get(header::VARY).is_none());
}

#[test]
fn each_coding_is_checked_by_its_own_etag() {
    let files = compressed();
    let path = "/assets/app-1a2b.js";
    let mut headers = accepting("br");
    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"14-br\""));
    assert_eq!(answer(&files, &Method::GET, path, &headers).status(), StatusCode::NOT_MODIFIED);
    // The plain file's tag isn't the compressed one's.
    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"14\""));
    assert_eq!(answer(&files, &Method::GET, path, &headers).status(), StatusCode::OK);
    // A proxy's weakened tag, in a list.
    headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"x\", W/\"14-br\""));
    assert_eq!(answer(&files, &Method::GET, path, &headers).status(), StatusCode::NOT_MODIFIED);
}

#[test]
fn only_reading_is_answered() {
    let post = answer(&built(), &Method::POST, "/", &HeaderMap::new());
    assert_eq!(post.status(), StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(post.headers()[header::ALLOW], "GET, HEAD");
}

#[test]
fn a_build_without_the_client_says_so() {
    let answer = get(&List(HashMap::new()), "/");
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
}
