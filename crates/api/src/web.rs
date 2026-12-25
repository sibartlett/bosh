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
pub const POLICY: &str = "default-src 'self'; script-src 'self'; style-src 'self'; img-src 'self' data: blob:; \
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
pub const WORKER: &str = "sw.js";

/// Lets crawlers in, so they read the `noindex` every answer carries: one
/// kept out by robots.txt never sees it, and may list an address linked
/// from elsewhere ([web.md](../../../specs/web.md#shape)). The server's
/// own, so a build without the client still has it.
pub const ROBOTS: &str = "User-agent: *\nDisallow:\n";

#[derive(RustEmbed)]
#[folder = "../../web/dist/"]
#[allow_missing = true]
struct Embedded;

/// A file of the built client.
pub struct Asset {
    pub bytes: Cow<'static, [u8]>,
    pub etag: String,
    pub mime: String,
}

/// Where the built client's files come from: embedded, or in tests a list.
pub trait Files {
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
pub fn is_file(path: &str) -> bool {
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

pub fn answer(files: &impl Files, method: &Method, path: &str, headers: &HeaderMap) -> Response {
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
