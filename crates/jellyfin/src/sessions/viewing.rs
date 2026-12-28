//! Validation for a remote request to display an item.

use axum::extract::{Path, State};
use axum::http::StatusCode;

use super::{Caller, Jellyfin, JfResult, Q, check_control, session_id};

/// Jellyfin 12.4 binds itemType as BaseItemKind, including kinds Bosh
/// doesn't serve. It binds itemId and itemName as required strings.
const KINDS: &str = "AggregateFolder Audio AudioBook BasePluginFolder Book BoxSet Channel ChannelFolderItem
    CollectionFolder Episode Folder Genre ManualPlaylistsFolder Movie LiveTvChannel LiveTvProgram MusicAlbum
    MusicArtist MusicGenre MusicVideo Person Photo PhotoAlbum Playlist PlaylistsFolder Program Recording Season
    Series Studio Trailer TvChannel TvProgram UserRootFolder UserView Video Year";

/// Acknowledgment only. Sending DisplayContent also needs visibility
/// checks for both profiles (#1099).
pub(super) async fn viewing(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<StatusCode> {
    let required = |name| q.get(name).map(str::trim).filter(|v| !v.is_empty());
    if required("ItemId").is_none()
        || required("ItemName").is_none()
        || !required("ItemType").is_some_and(|v| KINDS.split_whitespace().any(|kind| kind.eq_ignore_ascii_case(v)))
    {
        return Ok(StatusCode::BAD_REQUEST);
    }
    check_control(&jellyfin, &caller, session_id(&id)?)?;
    Ok(StatusCode::NO_CONTENT)
}
