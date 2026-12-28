//! Pictures: their tags, those an item carries, and the routes apps load
//! them from (jellyfin.md#pictures), at the size asked for
//! ([`crate::pictures`]).

use std::collections::HashMap;

use axum::Extension;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use uuid::Uuid;

use super::{Item, libraries};
use crate::client::Q;
use crate::ids::{hex, parse};
use crate::{AsAsked, Caller, Jellyfin, JfError, JfResult, MaybeCaller};

/// The pictures of a work and of the show it's of, by kind, as tags.
#[derive(Default)]
pub(super) struct Pictures {
    pub(super) posters: HashMap<Uuid, catalog::Picture>,
    backdrops: HashMap<Uuid, catalog::Picture>,
    logos: HashMap<Uuid, catalog::Picture>,
    pub(super) thumbs: HashMap<Uuid, catalog::Picture>,
}

impl Pictures {
    pub(super) async fn of(jellyfin: &Jellyfin, works: &[Uuid]) -> JfResult<Self> {
        let [posters, backdrops, logos, thumbs] =
            jellyfin.inner.catalog.chosen_pictures_of(works, ["poster", "backdrop", "logo", "thumb"]).await?;
        Ok(Self { posters, backdrops, logos, thumbs })
    }

    fn tag(map: &HashMap<Uuid, catalog::Picture>, work: Uuid) -> Option<String> {
        map.get(&work).map(|p| tag(&p.hash))
    }

    pub(super) fn poster(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.posters, work)
    }

    pub(super) fn backdrop(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.backdrops, work)
    }

    pub(super) fn logo(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.logos, work)
    }

    pub(super) fn thumb(&self, work: Uuid) -> Option<String> {
        Self::tag(&self.thumbs, work)
    }

    /// A season's or an episode's show's pictures, as Jellyfin gives them
    /// on its item.
    pub(super) fn of_show(&self, item: &mut Item, show: Uuid) {
        let id = hex(show);
        item.series_primary_image_tag = self.poster(show);
        if let Some(backdrop) = self.backdrop(show) {
            item.parent_backdrop_item_id = Some(id.clone());
            item.parent_backdrop_image_tags = Some(vec![backdrop]);
        }
        if let Some(logo) = self.logo(show) {
            item.parent_logo_item_id = Some(id.clone());
            item.parent_logo_image_tag = Some(logo);
        }
        if let Some(thumb) = self.thumb(show) {
            item.parent_thumb_item_id = Some(id);
            item.parent_thumb_image_tag = Some(thumb);
        }
    }
}

/// The aspect ratio of a picture whose size is known.
pub(super) fn aspect(picture: Option<&catalog::Picture>) -> Option<f64> {
    picture.and_then(|p| match (p.width, p.height) {
        (Some(w), Some(h)) if h > 0 => Some(w as f64 / h as f64),
        _ => None,
    })
}

/// A picture's tag: what changes when the picture does.
pub(crate) fn tag(hash: &str) -> String {
    hash.chars().take(32).collect()
}

/// The picture kinds apps ask for, as the catalog names them.
pub(crate) fn picture_kind(kind: &str) -> Option<&'static str> {
    Some(match kind {
        "primary" => "poster",
        "backdrop" => "backdrop",
        "logo" => "logo",
        "thumb" => "thumb",
        "banner" => "banner",
        "disc" => "disc",
        _ => return None,
    })
}

/// `/Items/{id}/Images/{kind}`: a work's chosen picture (an episode's
/// `Primary` is its still), at the size asked for ([`crate::pictures`]).
/// Apps load pictures without a token, as Jellyfin lets them: a work's id
/// opens its pictures and nothing else. With a token, as some apps send, a
/// work its profile doesn't see has no pictures.
pub(super) async fn image(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Path((id, kind)): Path<(String, String)>,
    q: Q,
) -> JfResult<Response> {
    picture(&jellyfin, caller, &id, &kind, &q, &headers).await
}

pub(super) async fn image_at(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Path((id, kind, index)): Path<(String, String, String)>,
    q: Q,
) -> JfResult<Response> {
    if index != "0" {
        return Err(JfError::NotFound);
    }
    picture(&jellyfin, caller, &id, &kind, &q, &headers).await
}

async fn picture(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    id: &str,
    kind: &str,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    let Some(kind) = picture_kind(kind) else { return Err(JfError::NotFound) };
    // A version's media source's id opens its work's pictures: with a token
    // it was given to, or alone while that sign-in works.
    let work = match &caller.0 {
        Some(caller) => jellyfin.item_named(caller.token.id, id).map(|item| item.id),
        None => jellyfin.source_pictured(id).await?.or_else(|| parse(id)),
    };
    let work = work.ok_or(JfError::NotFound)?;
    // A program matched to a work has the work's pictures.
    let work = crate::live_tv::program_work(jellyfin, work).unwrap_or(work);
    // A library's cover, its only picture, or a collection's, a box set's or a
    // playlist's cover or backdrop.
    let library = match kind {
        "poster" => libraries::cover(jellyfin, caller.0.as_ref(), work, q).await?,
        _ => None,
    };
    let listed = match library {
        Some(cover) => Some(cover),
        None => crate::lists::list_picture(jellyfin, caller.0.as_ref(), work, kind, q).await?,
    };
    if let Some((cover, tagged)) = listed {
        let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
        let hash = match metadata::cover::hash(&jellyfin.inner.catalog, blobs, &cover).await {
            Ok(Some(hash)) => hash,
            Ok(None) => return Err(JfError::NotFound),
            Err(err) => {
                tracing::error!(%work, "can't make a cover: {err}");
                return Err(JfError::Internal);
            }
        };
        return served_as(blobs, &hash, tagged, q, headers).await;
    }
    // A channel's logo is its primary picture.
    if kind == "poster"
        && let Some(logo) = crate::live_tv::logo(jellyfin, &caller, work, q).await?
    {
        return Ok(logo);
    }
    let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
    let catalog = &jellyfin.inner.catalog;
    if kind == "poster"
        && let Some(photo) = person_photo(jellyfin, caller.0.as_ref(), work).await?
    {
        return served(blobs, &photo, q, headers).await;
    }
    if let Some(caller) = caller.0
        && !catalog.sees(&caller.limits.access, work).await?
    {
        return Err(JfError::NotFound);
    }
    let mut picture = catalog.chosen_picture(work, kind).await?;
    // An episode's primary picture is its still. (A season's parent is its
    // show; an episode's, its season.)
    if picture.is_none()
        && kind == "poster"
        && catalog.parents(&[work]).await?.get(&work).is_some_and(|(parent, show)| parent != show)
    {
        picture = catalog.chosen_picture(work, "thumb").await?;
    }
    let picture = picture.ok_or(JfError::NotFound)?;
    served(blobs, &picture, q, headers).await
}

/// A person's photo, when `id` is a person: seen through their works with
/// a token, as a work's picture is by its id alone without one.
async fn person_photo(jellyfin: &Jellyfin, caller: Option<&Caller>, id: Uuid) -> JfResult<Option<catalog::Picture>> {
    let catalog = &jellyfin.inner.catalog;
    let Some(photo) = catalog.person_photo(id).await? else { return Ok(None) };
    if let Some(caller) = caller {
        let counts = catalog.people_counts(&caller.limits.access, &[id]).await?;
        if counts.get(&id).is_none_or(|n| *n == 0) {
            return Err(JfError::NotFound);
        }
    }
    Ok(Some(photo))
}

/// `/Persons/{name}/Images/{kind}`: the photo of someone credited in what
/// the profile sees, by their name. Genres and studios, which Jellyfin
/// has such routes for too, have no pictures, so no route answers theirs.
pub(super) async fn named_image(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Extension(asked): Extension<AsAsked>,
    Path((_, kind)): Path<(String, String)>,
    q: Q,
) -> JfResult<Response> {
    named_photo(&jellyfin, caller, &asked, &kind, &q, &headers).await
}

pub(super) async fn named_image_at(
    State(jellyfin): State<Jellyfin>,
    caller: MaybeCaller,
    headers: HeaderMap,
    Extension(asked): Extension<AsAsked>,
    Path((_, kind, index)): Path<(String, String, String)>,
    q: Q,
) -> JfResult<Response> {
    if index != "0" {
        return Err(JfError::NotFound);
    }
    named_photo(&jellyfin, caller, &asked, &kind, &q, &headers).await
}

/// Without a token, nobody has a photo here: an id is only known from the
/// server, but anyone can guess a name (or work out the tag of a photo
/// that's public elsewhere), and learn who is in titles hidden from them.
async fn named_photo(
    jellyfin: &Jellyfin,
    caller: MaybeCaller,
    asked: &AsAsked,
    kind: &str,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    // The name as it was asked for: the path routed is in lowercase.
    let name = asked.part(1).ok_or(JfError::NotFound)?;
    let (Some(caller), Some("poster")) = (caller.0, picture_kind(kind)) else { return Err(JfError::NotFound) };
    let Some(blobs) = &jellyfin.inner.blobs else { return Err(JfError::NotFound) };
    let photo = jellyfin.inner.catalog.person_photo_named(&caller.limits.access, &name).await?;
    served(blobs, &photo.ok_or(JfError::NotFound)?, q, headers).await
}

/// A picture from the blob store, at the size asked for.
async fn served(blobs: &metadata::Blobs, picture: &catalog::Picture, q: &Q, headers: &HeaderMap) -> JfResult<Response> {
    let tagged = q.get("tag").is_some_and(|t| t == tag(&picture.hash));
    served_as(blobs, &picture.hash, tagged, q, headers).await
}

/// The picture `hash` from the blob store, at the size asked for: kept for
/// good when it was asked for by the tag it has now.
async fn served_as(
    blobs: &metadata::Blobs,
    hash: &str,
    tagged: bool,
    q: &Q,
    headers: &HeaderMap,
) -> JfResult<Response> {
    crate::pictures::Asked { ask: crate::pictures::ask(q), source: hash, tagged, headers }.served(blobs).await
}
