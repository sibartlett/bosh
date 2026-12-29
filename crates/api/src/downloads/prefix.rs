//! Serve only the hash-covered part advertised at this check-in.
use std::sync::Arc;

use axum::body::Body;
use axum::http::{HeaderMap, Method};
use axum::response::{IntoResponse, Response};
use playback::Cut;
use playback::downloads::progressive::ReaderAccess;
use uuid::Uuid;

use super::{ApiError, AppState, downloads_of, file_answer, wanted};

/// Checking in uses the live session. A fetch must also keep its own key
/// throughout the read, including after conversion finishes.
pub(super) fn reader_access(
    state: &AppState,
    account: Uuid,
    profile: Uuid,
    device: Uuid,
    session: Option<Uuid>,
    key: Option<(String, playback::downloads::PrefixKey)>,
) -> ReaderAccess {
    let state = state.clone();
    ReaderAccess {
        account,
        profile,
        device,
        seer: state.seer.clone(),
        valid: Arc::new(move || {
            let state = state.clone();
            let key = key.clone();
            Box::pin(async move {
                if let Some(session) = session
                    && !state.accounts.sign_in_holds(session).await.unwrap_or(false)
                {
                    return false;
                }
                if let Some((key, scope)) = key {
                    let Some(downloads) = state.downloads.get() else { return false };
                    return downloads.prefix_key(&key).await == Some(scope);
                }
                true
            })
        }),
    }
}

pub(super) async fn serve(state: &AppState, method: &Method, headers: &HeaderMap, key: &str) -> Response {
    let downloads = take!(downloads_of(state));
    let Some(scope) = downloads.prefix_key(key).await else { return ApiError::not_found().into_response() };
    let cut = scope.sign_in.map_or_else(Cut::never, |id| state.sent_to.to(id));
    let access =
        reader_access(state, scope.account, scope.profile, scope.device, scope.sign_in, Some((key.to_owned(), scope)));
    let Ok(reader) = downloads.device_reader(access, scope.download).await else {
        return ApiError::not_found().into_response();
    };
    let Ok(manifest) = reader.manifest().await else { return ApiError::not_found().into_response() };
    if manifest.attempt != Some(scope.attempt)
        || scope.bytes > manifest.available
        || scope.bytes / playback::downloads::CHUNK_BYTES > manifest.hashes.len() as u64
    {
        return ApiError::not_found().into_response();
    }
    let size = scope.bytes;
    let part = take!(wanted(headers, size));
    let body = if method == Method::HEAD {
        Body::empty()
    } else {
        let range = part.clone().unwrap_or(0..size);
        let pieces = futures_util::stream::try_unfold((reader, range.start), move |(reader, offset)| async move {
            if offset == range.end {
                return Ok(None);
            }
            let limit = (range.end - offset).min(256 * 1024) as usize;
            let bytes = reader.read_at(scope.attempt, offset, limit).await.map_err(std::io::Error::other)?;
            let next = offset + bytes.len() as u64;
            Ok(Some((bytes, (reader, next))))
        });
        Body::from_stream(cut.guard(pieces))
    };
    file_answer(body, size, part.as_ref(), "video/mp4")
}
