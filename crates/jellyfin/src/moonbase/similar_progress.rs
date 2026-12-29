use std::collections::HashSet;

use axum::Json;
use axum::extract::{Path, State};
use serde::Serialize;
use serde_json::{Value, json};
use uuid::Uuid;

use crate::client::Q;
use crate::items::{self, Fields, Item};
use crate::{Caller, Jellyfin, JfError, JfResult, browse};

fn check_profile(caller: &Caller, q: &Q) -> JfResult<()> {
    for user in q.list("userId") {
        items::check_user(caller, &user)?;
    }
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "PascalCase")]
pub(super) struct Similar {
    items: Vec<Item>,
    total_record_count: usize,
}

pub(super) async fn similar(
    State(jf): State<Jellyfin>,
    caller: Caller,
    Path(id): Path<String>,
    q: Q,
) -> JfResult<Json<Similar>> {
    check_profile(&caller, &q)?;
    q.check_limit()?;
    let id = items::item_id(&jf, &caller, &id)?.id;
    // Moonbase treats nonpositive limits as absent. The catalog caps its ranking at 60.
    let limit = q.number("limit").filter(|n| *n > 0).and_then(|n| u32::try_from(n).ok()).unwrap_or(20);
    let excluded = q
        .list("excludeItemIds")
        .into_iter()
        .map(|id| Uuid::try_parse(&id).map_err(|_| JfError::Validation(&["excludeItemIds"])))
        .collect::<JfResult<HashSet<_>>>()?;
    let wanted = limit.saturating_add(u32::try_from(excluded.len()).unwrap_or(u32::MAX));
    let catalog = &jf.inner.catalog;
    let access = &caller.limits.access;
    let like = catalog.works_like(access, id, wanted, catalog::BoxSetFilms::First).await?;
    // The shared ranking returns no rows for both an invisible source and a visible one without peers.
    if like.is_empty() && !catalog.sees(access, id).await? {
        return Err(JfError::NotFound);
    }
    let works: Vec<_> =
        like.into_iter().filter(|w| !excluded.contains(&w.id)).take(limit as usize).map(browse::listed).collect();
    let items =
        if works.is_empty() { Vec::new() } else { items::build(&jf, &caller, works, Fields::default()).await? };
    Ok(Json(Similar { total_record_count: items.len(), items }))
}

pub(super) async fn mine(caller: Caller, q: Q) -> JfResult<Json<Value>> {
    check_profile(&caller, &q)?;
    // Only progressive downloads started by this sign-in can match Moonfin's PlaySessionId.
    // Jellyfin apps get originals. HLS plays and the browser's offline conversions never qualify,
    // even with the same profile, device name or a client-supplied job id.
    Ok(Json(json!([])))
}
