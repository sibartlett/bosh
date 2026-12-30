//! Show a visible item on a connected Jellyfin player.

use axum::extract::{Path, State};
use axum::http::StatusCode;

use super::{Caller, Jellyfin, JfError, JfResult, Q, check_control, general_command, hex, refused, session_id};
use crate::{Presented, items};

/// Jellyfin 12.4 binds itemType as BaseItemKind, including kinds Bosh
/// doesn't serve. It binds itemId and itemName as required strings.
const KINDS: &str = "AggregateFolder Audio AudioBook BasePluginFolder Book BoxSet Channel ChannelFolderItem
    CollectionFolder Episode Folder Genre ManualPlaylistsFolder Movie LiveTvChannel LiveTvProgram MusicAlbum
    MusicArtist MusicGenre MusicVideo Person Photo PhotoAlbum Playlist PlaylistsFolder Program Recording Season
    Series Studio Trailer TvChannel TvProgram UserRootFolder UserView Video Year";

/// Use the item's own name and kind. The required query fields can be
/// stale or describe something the player must never see.
pub(super) async fn viewing(
    State(jellyfin): State<Jellyfin>,
    caller: Caller,
    Presented(raw): Presented,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<StatusCode> {
    let required = |name| q.get(name).map(str::trim).filter(|v| !v.is_empty());
    let Some(item) = required("ItemId") else { return Ok(StatusCode::BAD_REQUEST) };
    if required("ItemName").is_none()
        || !required("ItemType").is_some_and(|v| KINDS.split_whitespace().any(|kind| kind.eq_ignore_ascii_case(v)))
    {
        return Ok(StatusCode::BAD_REQUEST);
    }
    let id = session_id(&id)?;
    check_control(&jellyfin, &caller, id).await?;
    let (number, player) = {
        let apps = jellyfin.apps();
        let app = apps
            .app_by_target(id)
            .filter(|app| app.target.takes("DisplayContent"))
            .ok_or(JfError::BadRequest("jellyfin.notSupported"))?;
        let (number, socket) = app.sockets.last().ok_or(JfError::NotFound)?;
        (*number, socket.raw.upgrade().ok_or(JfError::NotFound)?)
    };
    let item = items::item_id(&jellyfin, &caller, item)?.id;
    let (name, kind) = items::display(&jellyfin, &caller, item).await?;

    // Control requires the same account and profile. The one lookup covers
    // both only while the sign-ins, role and limits still match. Check the
    // socket's actual token: signing in again can reuse a sign-in's id.
    let accounts = &jellyfin.inner.accounts;
    let remote = accounts.jellyfin_token_checked(&raw).await?.ok_or(JfError::Unauthorized)?;
    let token = accounts.jellyfin_token_checked(&player).await?.ok_or(JfError::NotFound)?;
    if remote.id != caller.token.id
        || remote.profile != caller.token.profile
        || remote.account != caller.token.account
        || token.account != remote.account
        || token.profile != remote.profile
        || token.role != caller.token.role
        || jellyfin.limits_of(&token).await? != caller.limits
    {
        return Err(JfError::NotFound);
    }

    let arguments =
        [("ItemId".into(), hex(item).into()), ("ItemName".into(), name.into()), ("ItemType".into(), kind.into())]
            .into_iter()
            .collect();
    let message = general_command(&jellyfin.inner, "DisplayContent", arguments, remote.profile);
    // Keep the socket and its capabilities in place until the frame is queued.
    let apps = jellyfin.apps();
    let app = apps
        .by_token
        .get(&token.id)
        .filter(|app| {
            app.target.id == id && app.registration.is_some() && app.sockets.last().is_some_and(|s| s.0 == number)
        })
        .ok_or(JfError::NotFound)?;
    if !app.target.takes("DisplayContent") {
        return Err(JfError::BadRequest("jellyfin.notSupported"));
    }
    app.target.pass(vec![message]).map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}
