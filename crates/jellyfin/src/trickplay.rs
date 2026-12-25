//! Seek previews as Jellyfin 10.9 and later give them
//! ([jellyfin.md](../../../specs/jellyfin.md#trickplay)): `Trickplay` on
//! items (in `items/sources.rs`), and their sheets and image playlist here, as
//! Jellyfin's `TrickplayController` answers them. Swiftfin fetches the
//! sheets by index; jellyfin-web and Jellyfin Media Player too; the
//! playlist is for players that read HLS image playlists.

use axum::Router;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, header};
use axum::response::{IntoResponse, Response};
use catalog::PreviewSet;
use uuid::Uuid;

use crate::client::{Client, Q, query_value};
use crate::erased::get;
use crate::play::{Named, copy_named};
use crate::{Caller, Jellyfin, JfError, JfResult};

pub(crate) fn routes() -> Router<Jellyfin> {
    Router::new().route("/videos/{id}/trickplay/{width}/{file}", get(trickplay))
}

/// `GET /Videos/{itemId}/Trickplay/{width}/tiles.m3u8` and
/// `/Videos/{itemId}/Trickplay/{width}/{index}.jpg`, with `mediaSourceId`
/// (else the item's first copy): the image playlist, or a sheet. `404`
/// for a width the server doesn't make, a sheet past the last, or a copy
/// with no previews made.
async fn trickplay(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path((id, width, file)): Path<(String, String, String)>,
    q: Q,
    uri: Uri,
    headers: HeaderMap,
) -> JfResult<Response> {
    let item = jellyfin.item_named(caller.token.id, &id).ok_or(JfError::NotFound)?;
    let (source, set) = previews_of(&jellyfin, &caller, item, q.get("MediaSourceId")).await?;
    if width.parse::<i64>().ok() != Some(set.width) {
        return Err(JfError::NotFound);
    }
    if file.eq_ignore_ascii_case("tiles.m3u8") {
        // The caller's own token, as Jellyfin writes it: a player loading
        // the playlist's images sends no header.
        let client = Client::of(&headers);
        let token = client.token.or_else(|| query_value(uri.query(), &["api_key", "apikey"])).unwrap_or_default();
        let mut response = playlist(&set, &source, &token).into_response();
        response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/x-mpegURL"));
        return Ok(response);
    }
    let index = sheet_index(&file).ok_or(JfError::NotFound)?;
    // Apps write the address themselves, so it stays when the set is made
    // again: kept, but asked about each time, by when it was made.
    let tag = format!("\"{}-{index}\"", set.made);
    let unchanged = headers.get(header::IF_NONE_MATCH).and_then(|v| v.to_str().ok()).is_some_and(|v| {
        // Compared weakly, as If-None-Match is.
        v.split(',').map(str::trim).any(|t| t.strip_prefix("W/").unwrap_or(t) == tag || t == "*")
    });
    let previews = jellyfin.inner.playback.previews().ok_or(JfError::NotFound)?;
    let mut response = if unchanged {
        if index >= set.sheets {
            return Err(JfError::NotFound);
        }
        StatusCode::NOT_MODIFIED.into_response()
    } else {
        let sheet = previews.sheet(&set, index).await.ok_or(JfError::NotFound)?;
        let mut response = sheet.into_response();
        response.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("image/jpeg"));
        response
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static("private, no-cache"));
    if let Ok(tag) = HeaderValue::from_str(&tag) {
        headers.insert(header::ETAG, tag);
    }
    Ok(response)
}

/// Someone opened `work` in an app (its page, or playing it): its previews
/// are made at once if they aren't yet (scanning.md#seek-previews), apart
/// from the answer.
pub(crate) fn opened(jellyfin: &Jellyfin, caller: &Caller, work: Uuid) {
    let Some(previews) = jellyfin.inner.playback.previews() else { return };
    let (catalog, access) = (jellyfin.inner.catalog.clone(), caller.limits.access.clone());
    tokio::spawn(async move {
        // Only a work the caller may play, and of it the copies they may.
        let files: Vec<Uuid> = match catalog.work_to_play(&access, work).await {
            Ok(Some(found)) => found.copies.iter().flat_map(|c| c.parts.iter().map(|p| p.file)).collect(),
            Ok(None) => return,
            Err(err) => {
                tracing::warn!(work = %work, "seek previews can't be queued for a work opened: {err}");
                return;
            }
        };
        if let Err(err) = previews.opened_only(work, Some(&files)).await {
            tracing::warn!(work = %work, "seek previews can't be queued for a work opened: {err}");
        }
    });
}

/// The media source asked for, or the version the item's id names, or, with
/// no source asked for, the title's first: its id, and its copy's previews.
async fn previews_of(
    jellyfin: &Jellyfin,
    caller: &Caller,
    item: Named,
    source: Option<&str>,
) -> JfResult<(String, PreviewSet)> {
    let found = jellyfin.inner.catalog.work_to_play(&caller.limits.access, item.id).await?.ok_or(JfError::NotFound)?;
    let copy = match source {
        Some(source) => {
            let named = copy_named(jellyfin, &caller.token, item.id, source).await?;
            Some(named.or(item.copy).ok_or(JfError::NotFound)?)
        }
        None => item.copy,
    };
    let copy = found.copies.into_iter().find(|c| copy.is_none_or(|id| c.id == id)).ok_or(JfError::NotFound)?;
    // A copy of several parts has none yet.
    let [part] = copy.parts.as_slice() else { return Err(JfError::NotFound) };
    let set = jellyfin.inner.catalog.previews_of_file(part.file).await?.ok_or(JfError::NotFound)?;
    Ok((jellyfin.inner.keys.media_source(caller.token.id, copy.id), set))
}

/// `{index}.jpg`'s index.
fn sheet_index(file: &str) -> Option<i64> {
    let n = file.strip_suffix(".jpg")?;
    if n.is_empty() || n.len() > 6 || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    n.parse().ok()
}

/// Jellyfin's image playlist for a set (`TrickplayManager.GetHlsPlaylist`),
/// its quirks kept: `TARGETDURATION` is the number of sheets, each sheet
/// lasts its thumbnails' time, the last only its own, and each address
/// carries the media source and the caller's token.
pub(crate) fn playlist(set: &PreviewSet, source: &str, token: &str) -> String {
    let per_sheet = (set.columns * set.rows).max(1);
    let thumbnail = set.interval_ms as f64 / 1000.0;
    let held = set.held();
    let sheets = (held + per_sheet - 1) / per_sheet;
    let mut out = String::new();
    out.push_str("#EXTM3U\n");
    out.push_str(&format!("#EXT-X-TARGETDURATION:{sheets}\n"));
    out.push_str("#EXT-X-VERSION:7\n#EXT-X-MEDIA-SEQUENCE:1\n#EXT-X-PLAYLIST-TYPE:VOD\n#EXT-X-IMAGES-ONLY\n");
    for i in 0..sheets {
        let here = (held - i * per_sheet).min(per_sheet);
        out.push_str(&format!("#EXTINF:{},\n", number(thumbnail * here as f64)));
        out.push_str(&format!(
            "#EXT-X-TILES:RESOLUTION={}x{},LAYOUT={}x{},DURATION={}\n",
            set.width,
            set.height,
            set.columns,
            set.rows,
            number(thumbnail)
        ));
        out.push_str(&format!("{i}.jpg?MediaSourceId={source}&ApiKey={}\n", encode(token)));
    }
    out.push_str("#EXT-X-ENDLIST\n");
    out
}

/// A number as Jellyfin writes it (`0.###`): at most three decimals, none
/// that are zeros.
fn number(n: f64) -> String {
    let text = format!("{n:.3}");
    let text = text.trim_end_matches('0').trim_end_matches('.');
    text.to_owned()
}

/// A token for a query: tokens are hex, but nothing else is let through.
fn encode(token: &str) -> String {
    token.chars().filter(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '~')).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use catalog::PreviewKey;

    fn set(count: i64) -> PreviewSet {
        PreviewSet {
            key: PreviewKey { fingerprint: vec![1], size: 1 },
            made: 0,
            width: 320,
            height: 134,
            interval_ms: 10_000,
            columns: 10,
            rows: 10,
            count,
            sheets: (count + 99) / 100,
            bytes: 0,
        }
    }

    #[test]
    fn the_playlist_is_jellyfins() {
        let text = playlist(&set(250), "abc", "tok");
        assert_eq!(
            text,
            "#EXTM3U\n#EXT-X-TARGETDURATION:3\n#EXT-X-VERSION:7\n#EXT-X-MEDIA-SEQUENCE:1\n#EXT-X-PLAYLIST-TYPE:VOD\n\
             #EXT-X-IMAGES-ONLY\n\
             #EXTINF:1000,\n#EXT-X-TILES:RESOLUTION=320x134,LAYOUT=10x10,DURATION=10\n0.jpg?MediaSourceId=abc&ApiKey=tok\n\
             #EXTINF:1000,\n#EXT-X-TILES:RESOLUTION=320x134,LAYOUT=10x10,DURATION=10\n1.jpg?MediaSourceId=abc&ApiKey=tok\n\
             #EXTINF:500,\n#EXT-X-TILES:RESOLUTION=320x134,LAYOUT=10x10,DURATION=10\n2.jpg?MediaSourceId=abc&ApiKey=tok\n\
             #EXT-X-ENDLIST\n"
        );
    }

    /// A set whose file couldn't be read to its end lists the sheets it has.
    #[test]
    fn a_set_cut_short_lists_only_its_sheets() {
        let short = PreviewSet { sheets: 2, bytes: 250_000, ..set(720) };
        let text = playlist(&short, "abc", "tok");
        assert_eq!(text.matches("#EXTINF:1000,").count(), 2, "{text}");
        assert!(!text.contains("2.jpg"), "{text}");
        let info = crate::items::TrickplayInfo::of(&short);
        assert_eq!((info.thumbnail_count, info.bandwidth), (200, 1_000));
    }

    #[test]
    fn numbers_are_written_as_jellyfin_writes_them() {
        assert_eq!(number(10.0), "10");
        assert_eq!(number(2.5), "2.5");
        assert_eq!(number(7.0 / 3.0), "2.333");
    }

    #[test]
    fn sheets_are_named_by_index() {
        assert_eq!(sheet_index("0.jpg"), Some(0));
        assert_eq!(sheet_index("12.jpg"), Some(12));
        assert_eq!(sheet_index("tiles.m3u8"), None);
        assert_eq!(sheet_index("-1.jpg"), None);
        assert_eq!(sheet_index(".jpg"), None);
    }
}
