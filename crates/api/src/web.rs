//! The web client, served at every address that isn't the API's
//! ([web.md](../../../specs/web.md#stack)). Release builds embed `web/dist`;
//! debug builds read it from disk (rust-embed's own behavior), so a rebuilt
//! client shows without rebuilding the server. A path that isn't a file is
//! one of the client's own addresses, and gets its page.

use std::borrow::Cow;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rust_embed::RustEmbed;

use crate::compress::Coding;

/// Only the server's own scripts, styles, pictures, workers and requests
/// ([api.md](../../../specs/api.md#headers)).
const POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; \
                      media-src 'self' blob:; connect-src 'self'; worker-src 'self'; object-src 'none'; \
                      base-uri 'none'; form-action 'self'; frame-ancestors 'none'";

/// The policy for a page that also reaches `origin`: Settings at the
/// address on this network fetches the check's answer at Bosh's address
/// (remote.md#from-home).
pub(crate) fn policy_reaching(origin: &str) -> String {
    POLICY.replacen("connect-src 'self'", &format!("connect-src 'self' {origin}"), 1)
}

/// Whether `policy` is the client's own.
pub(crate) fn is_policy(policy: &HeaderValue) -> bool {
    policy.as_bytes() == POLICY.as_bytes()
}

/// The service worker's script ([web.md](../../../specs/web.md#the-installed-app)):
/// at the root, so its scope is the whole client.
const WORKER: &str = "sw.js";

/// Lets crawlers in, so they read the `noindex` every answer carries: one
/// kept out by robots.txt never sees it, and may list an address linked
/// from elsewhere ([web.md](../../../specs/web.md#shape)). The server's
/// own, so a build without the client still has it.
const ROBOTS: &str = "User-agent: *\nDisallow:\n";

#[derive(RustEmbed)]
#[folder = "../../web/dist/"]
#[allow_missing = true]
struct Embedded;

/// A file of the built client.
pub(crate) struct Asset {
    bytes: Cow<'static, [u8]>,
    etag: String,
    mime: String,
}

/// Where the built client's files come from: embedded, or in tests a list.
pub(crate) trait Files {
    fn get(&self, path: &str) -> Option<Asset>;
}

struct EmbeddedFiles;

impl Files for EmbeddedFiles {
    fn get(&self, path: &str) -> Option<Asset> {
        let file = Embedded::get(path)?;
        let hash = file.metadata.sha256_hash();
        let etag = format!("\"{}\"", hash.iter().take(12).map(|b| format!("{b:02x}")).collect::<String>());
        Some(Asset { mime: file.metadata.mimetype().to_owned(), bytes: file.data, etag })
    }
}

/// Answers a request for the web client.
pub(crate) async fn serve(request: Request) -> Response {
    answer(&EmbeddedFiles, request.method(), request.uri().path(), request.headers())
}

/// Whether `path` names a file inside the client's folder, and nothing
/// outside it.
fn is_plain(path: &str) -> bool {
    // No `\` or `:`, so not a Windows path or drive either (debug builds
    // read from disk).
    !path.contains(['\\', ':']) && path.split('/').all(|part| !part.is_empty() && part != "." && part != "..")
}

/// Whether a path names one of the build's files rather than one of the
/// client's own addresses, which may have dots in them (`/people/J.K.`).
fn is_file(path: &str) -> bool {
    const KINDS: [&str; 12] = ["js", "mjs", "css", "map", "html", "json", "ico", "png", "svg", "webp", "woff2", "txt"];
    path.starts_with("assets/")
        || path.rsplit_once('.').is_some_and(|(_, kind)| KINDS.contains(&kind.to_ascii_lowercase().as_str()))
}

/// Whether `If-None-Match` names `etag`: one of its list, or `*`. A proxy
/// that compressed the answer itself may have weakened it (`W/`).
fn unchanged(headers: &HeaderMap, etag: &str) -> bool {
    headers
        .get_all(header::IF_NONE_MATCH)
        .iter()
        .filter_map(|v| v.to_str().ok())
        .any(|value| value.split(',').map(str::trim).any(|tag| tag == "*" || tag.trim_start_matches("W/") == etag))
}

pub(crate) fn answer(files: &impl Files, method: &Method, path: &str, headers: &HeaderMap) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET, HEAD")]).into_response();
    }
    if path == "/robots.txt" {
        let body = if method == Method::HEAD { "" } else { ROBOTS };
        return ([(header::CONTENT_TYPE, "text/plain; charset=utf-8"), (header::CACHE_CONTROL, "no-cache")], body)
            .into_response();
    }
    let wanted = match path.trim_start_matches('/') {
        "" => "index.html",
        rest => rest,
    };
    let found = if is_plain(wanted) { files.get(wanted).map(|asset| (wanted, asset)) } else { None };
    let (name, asset) = match found {
        Some(found) => found,
        // A missing file is missing; any other address is the client's.
        None if is_file(wanted) => {
            return StatusCode::NOT_FOUND.into_response();
        }
        None => match files.get("index.html") {
            Some(page) => ("index.html", page),
            None => {
                let text = "The web client isn't in this build: build it with `bun run build` in web/.";
                return (StatusCode::NOT_FOUND, text).into_response();
            }
        },
    };

    // Built compressed beside it (vite.config.ts): the coding the request
    // wants most, with an ETag of its own, so a cache never mixes them up.
    let variants: Vec<(Coding, Asset)> = [(Coding::Brotli, "br"), (Coding::Gzip, "gz")]
        .into_iter()
        .filter_map(|(coding, end)| files.get(&format!("{name}.{end}")).map(|file| (coding, file)))
        .collect();
    let offered: Vec<Coding> = variants.iter().map(|(coding, _)| *coding).collect();
    let picked = crate::compress::chosen(headers, &offered)
        .and_then(|coding| variants.into_iter().find(|(offer, _)| *offer == coding));
    let (asset, coding) = match picked {
        Some((coding, file)) => {
            let etag = format!("{}-{}\"", asset.etag.trim_end_matches('"'), coding.name());
            (Asset { etag, mime: asset.mime, bytes: file.bytes }, Some(coding))
        }
        None => (asset, None),
    };

    let mut response = if unchanged(headers, &asset.etag) {
        StatusCode::NOT_MODIFIED.into_response()
    } else if method == Method::HEAD {
        StatusCode::OK.into_response()
    } else {
        Body::from(asset.bytes).into_response()
    };
    let out = response.headers_mut();
    if let Ok(mime) = HeaderValue::from_str(&asset.mime) {
        out.insert(header::CONTENT_TYPE, mime);
    }
    if let Ok(etag) = HeaderValue::from_str(&asset.etag) {
        out.insert(header::ETAG, etag);
    }
    if let Some(coding) = coding {
        out.insert(header::CONTENT_ENCODING, HeaderValue::from_static(coding.name()));
    }
    if !offered.is_empty() {
        crate::compress::vary(out);
    }
    // Vite names built files by their contents, so they never change. The
    // rest, the service worker among them, are asked about each time, so a
    // new build's worker is found at the next opening.
    let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    // The page's policy, and the worker's: what it fetches is held to it.
    if name.ends_with(".html") || name == WORKER {
        out.insert(header::CONTENT_SECURITY_POLICY, HeaderValue::from_static(POLICY));
    }
    response
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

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
        let page = include_str!("../../../web/index.html");
        let head = page.split("</head>").next().unwrap_or_default();
        assert!(head.contains(r#"<script src="/theme.js"></script>"#));
        assert!(!page.contains("<script>"), "no inline script");
        assert!(POLICY.contains("script-src 'self';"));
        assert!(include_str!("../../../web/public/theme.js").contains("bosh-theme"));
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
        let page = include_str!("../../../web/index.html");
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
        assert_eq!(
            get(&built(), "/people/J.K. Simmons").status(),
            StatusCode::OK,
            "an address with a dot is the client's"
        );
    }

    #[test]
    fn nothing_outside_the_folder_is_reached() {
        for path in
            ["/../Cargo.toml", "/assets/../../secret.key", "/assets//x.js", "/a\\..\\b.js", "/C:/Windows/win.ini"]
        {
            let answer = get(&built(), path);
            assert_ne!(
                answer.headers().get(header::CONTENT_TYPE).map(|t| t.to_str().unwrap()),
                Some("text/javascript")
            );
        }
    }

    #[test]
    fn an_unchanged_file_isnt_sent_again() {
        let mut headers = HeaderMap::new();
        headers.insert(header::IF_NONE_MATCH, HeaderValue::from_static("\"14\""));
        assert_eq!(answer(&built(), &Method::GET, "/assets/app-1a2b.js", &headers).status(), StatusCode::NOT_MODIFIED);
    }

    fn accepting(value: &'static str) -> HeaderMap {
        let mut headers = HeaderMap::new();
        headers.insert(header::ACCEPT_ENCODING, HeaderValue::from_static(value));
        headers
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
}
