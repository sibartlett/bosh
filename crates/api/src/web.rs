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

/// Only the server's own scripts, styles, pictures and requests
/// ([api.md](../../../specs/api.md#headers)).
const POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; \
                      media-src 'self' blob:; connect-src 'self'; object-src 'none'; base-uri 'none'; \
                      form-action 'self'; frame-ancestors 'none'";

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

pub(crate) fn answer(files: &impl Files, method: &Method, path: &str, headers: &HeaderMap) -> Response {
    if method != Method::GET && method != Method::HEAD {
        return (StatusCode::METHOD_NOT_ALLOWED, [(header::ALLOW, "GET, HEAD")]).into_response();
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

    let mut response = if headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()) == Some(&asset.etag) {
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
    // Vite names built files by their contents, so they never change.
    let cache = if name.starts_with("assets/") { "public, max-age=31536000, immutable" } else { "no-cache" };
    out.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    if name.ends_with(".html") {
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
