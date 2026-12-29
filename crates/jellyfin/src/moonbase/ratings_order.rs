//! Moonfin sorts the ratings locally. Its collection Playlist tab saves a
//! preference for the signed-in viewer, never a shared edit.

use std::collections::HashSet;

use axum::Json;
use axum::extract::{FromRequest, Path, Request, State};
use axum::http::StatusCode;
use bytes::Bytes;
use catalog::Catalog;
use serde::Serialize;
use uuid::Uuid;

use super::SignedIn;
use crate::ids::{hex, parse};
use crate::items::{LIKED_FROM, libraries};
use crate::lists::CONTENTS_AT_MOST;
use crate::{Caller, Jellyfin, JfError, JfResult, Presented};

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Ratings {
    items: Vec<Rating>,
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
struct Rating {
    item_id: String,
    rating: f64,
    likes: bool,
}

pub(super) async fn mine(State(jf): State<Jellyfin>, SignedIn(caller): SignedIn) -> JfResult<Json<Ratings>> {
    let views = libraries(&jf, &caller).await?;
    if views.is_empty() {
        return Ok(Json(Ratings { items: Vec::new() }));
    }
    let access = caller.limits.access.narrowed(views.into_iter().map(|l| l.id).collect());
    let ratings = jf.inner.catalog.item_ratings(&access, caller.token.profile).await?;
    let items = ratings
        .into_iter()
        .map(|(id, rating)| Rating { item_id: hex(id), rating, likes: rating >= LIKED_FROM })
        .collect();
    Ok(Json(Ratings { items }))
}

async fn members(jf: &Jellyfin, caller: &Caller, id: Uuid, order: &[Uuid]) -> JfResult<HashSet<Uuid>> {
    let catalog = &jf.inner.catalog;
    let collection = catalog.collection(id).await?.filter(|c| c.builtin.is_none()).ok_or(JfError::NotFound)?;
    let views = libraries(jf, caller).await?;
    let library = views.iter().find(|l| l.id == collection.library).ok_or(JfError::NotFound)?;
    let (access, profile) = (&caller.limits.access, caller.token.profile);
    let admin = caller.token.role.is_admin();
    if order.is_empty() {
        // A first read or reset needs only the collection's visibility.
        return if admin || catalog.collection_shown_to(access, profile, &collection).await? {
            Ok(HashSet::new())
        } else {
            Err(JfError::NotFound)
        };
    }
    let (works, total) = catalog.collection_works(access, profile, &collection, None, 0, CONTENTS_AT_MOST).await?;
    if !catalog.collection_shown(access, profile, &collection, total, admin).await? {
        return Err(JfError::NotFound);
    }
    let mut visible: HashSet<_> = works.iter().copied().collect();
    // Moonfin expands a series into its episodes just as a recursive
    // /Items request does. Never take an arbitrary child of a member.
    if library.kind == "shows" && order.iter().any(|id| !visible.contains(id)) {
        let (episodes, _) = catalog.works_within(access, &works, &["episode"], true, 0, CONTENTS_AT_MOST).await?;
        visible.extend(episodes.into_iter().map(|(_, id)| id));
    }
    Ok(visible)
}

pub(super) async fn read(
    State(jf): State<Jellyfin>,
    SignedIn(caller): SignedIn,
    Path(id): Path<String>,
) -> JfResult<Json<Vec<String>>> {
    let id = parse(&id).ok_or(JfError::NotFound)?;
    let saved = jf.inner.catalog.personal_collection_order(caller.token.profile, id).await?;
    let visible = members(&jf, &caller, id, &saved).await?;
    Ok(Json(saved.into_iter().filter(|id| visible.contains(id)).map(hex).collect()))
}

pub(super) struct Order(Vec<Uuid>);

impl FromRequest<Jellyfin> for Order {
    type Rejection = StatusCode;

    async fn from_request(request: Request, jf: &Jellyfin) -> Result<Self, StatusCode> {
        if !crate::users::is_json(request.headers()) {
            return Err(StatusCode::UNSUPPORTED_MEDIA_TYPE);
        }
        let bytes = Bytes::from_request(request, jf).await.map_err(|err| err.status())?;
        let ids: Vec<String> = serde_json::from_slice(&bytes).map_err(|_| StatusCode::BAD_REQUEST)?;
        if ids.len() > CONTENTS_AT_MOST as usize {
            return Err(StatusCode::PAYLOAD_TOO_LARGE);
        }
        let mut seen = HashSet::new();
        let mut order = Vec::with_capacity(ids.len());
        for text in ids {
            let id = parse(&text).filter(|id| seen.insert(*id)).ok_or(StatusCode::BAD_REQUEST)?;
            order.push(id);
        }
        Ok(Self(order))
    }
}

pub(super) async fn save(
    State(jf): State<Jellyfin>,
    SignedIn(mut caller): SignedIn,
    Presented(presented): Presented,
    Path(id): Path<String>,
    Order(order): Order,
) -> JfResult<StatusCode> {
    let id = parse(&id).ok_or(JfError::NotFound)?;
    // The body can arrive after a password change, a replacement token
    // with the same session id, a new restriction or a shared edit.
    let accounts = &jf.inner.accounts;
    let tx = accounts
        .write_for_jellyfin_token(caller.token.id)
        .await
        .map_err(|_| JfError::Internal)?
        .ok_or(JfError::Unauthorized)?;
    caller.token = accounts
        .jellyfin_token_checked(&presented)
        .await?
        .filter(|t| t.id == caller.token.id && t.profile == caller.token.profile)
        .ok_or(JfError::Unauthorized)?;
    caller.limits = jf.limits_of(&caller.token).await?;
    let visible = members(&jf, &caller, id, &order).await?;
    if order.iter().any(|work| !visible.contains(work)) {
        return Err(JfError::NotFound);
    }
    Catalog::save_personal_collection_order(tx, caller.token.profile, id, &order).await?;
    Ok(StatusCode::NO_CONTENT)
}
