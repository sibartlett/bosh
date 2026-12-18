//! Titles that aren't here (automation.md#titles-that-arent-here): what's
//! asked of the provider for them, only as they're shown, and kept as the
//! catalog's references. Search everywhere asks once per query; a title's
//! page asks for its own details when they aren't kept, or are over a week
//! old; a work's recommendations, kept with their details from the
//! refresh's own call, are asked for again when shown after a week (a
//! person's credits come with their details, in [`crate::people`]). Each
//! waits a few seconds at most ([`WAITS_AT_MOST`]), and shows what's kept
//! without.
//!
//! Posters are fetched by the server, never by the browser from TMDB, the
//! first time each is asked for, and kept with the reference.

use std::time::Duration;

use catalog::{Catalog, CatalogError, NewTitle, TitleNotHere};
use integrations::{Connections, OutsideClient, StoreError};
use metadata_api::{MetadataProvider, ProviderError, TitleFound};
use uuid::Uuid;

use crate::Blobs;

/// How long a page waits for the provider before it shows what's kept
/// without.
pub const WAITS_AT_MOST: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum NotHereError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Connections(#[from] StoreError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("the provider took too long")]
    TimedOut,
    /// There's no TMDB connection to ask.
    #[error("there's no provider to ask")]
    NoProvider,
}

/// A title as the catalog keeps it, from what the provider gave.
pub fn new_title(found: &TitleFound) -> NewTitle {
    NewTitle {
        kind: found.kind.to_owned(),
        tmdb: found.id.clone(),
        title: found.title.clone(),
        date: found.date.clone(),
        year: found.year,
        overview: found.overview.clone(),
        poster_url: found.poster.clone(),
        seasons: found.seasons.clone(),
    }
}

/// The open TMDB connection, if there's one.
async fn provider(connections: &Connections) -> Result<std::sync::Arc<dyn MetadataProvider>, NotHereError> {
    crate::provider(connections).await?.ok_or(NotHereError::NoProvider)
}

/// `asked`, waiting [`WAITS_AT_MOST`] at most.
async fn waited<T>(asked: impl Future<Output = metadata_api::Result<T>>) -> Result<T, NotHereError> {
    Ok(tokio::time::timeout(WAITS_AT_MOST, asked).await.map_err(|_| NotHereError::TimedOut)??)
}

/// The language titles that aren't here are asked in: the server's, with
/// its country's form (catalog.md#languages).
pub async fn language(catalog: &Catalog) -> Result<String, CatalogError> {
    let defaults = catalog.defaults().await?;
    Ok(crate::provider_language(&defaults.language, &defaults.country))
}

/// Search everywhere: what TMDB finds for `query`, in its order, kept as
/// references. Their kinds and TMDB ids; those here among them too, for
/// the catalog's reads to leave out.
pub async fn search(
    catalog: &Catalog,
    connections: &Connections,
    query: &str,
) -> Result<Vec<(String, String)>, NotHereError> {
    let provider = provider(connections).await?;
    let language = language(catalog).await?;
    let found = waited(provider.search_titles(query, &language)).await?;
    let titles: Vec<NewTitle> = found.iter().map(new_title).collect();
    catalog.keep_titles(&titles).await?;
    Ok(titles.into_iter().map(|t| (t.kind, t.tmdb)).collect())
}

/// The title of `kind` with TMDB's id `tmdb`, for its page: fetched
/// when it isn't kept, was fetched over a week ago, or is a show whose
/// seasons aren't known. What's kept shows when TMDB can't be asked.
/// `None` when TMDB has no such title, or it's here.
pub async fn fetch_title(
    catalog: &Catalog,
    connections: &Connections,
    kind: &str,
    tmdb: &str,
) -> Result<Option<TitleNotHere>, NotHereError> {
    let kept = catalog.title_not_here(kind, tmdb).await?;
    if kept.as_ref().is_some_and(|kept| !catalog.title_due(kept)) {
        return Ok(kept);
    }
    let asked = async {
        let provider = provider(connections).await?;
        let language = language(catalog).await?;
        waited(provider.title(kind, tmdb, &language)).await
    };
    match asked.await {
        Ok(Some(found)) => {
            catalog.keep_titles(&[new_title(&found)]).await?;
            Ok(catalog.title_not_here(kind, tmdb).await?)
        }
        Ok(None) => Ok(None),
        Err(err) if kept.is_some() => {
            tracing::info!("a title that isn't here can't be fetched again now: {err}");
            Ok(kept)
        }
        Err(err) => Err(err),
    }
}

/// `work`'s recommendations that aren't here, as kept, in TMDB's order:
/// its lists asked for again first when they're due
/// ([`Catalog::recommended_not_here`]). What's kept shows when TMDB
/// can't be asked.
pub async fn recommended(
    catalog: &Catalog,
    connections: &Connections,
    work: Uuid,
) -> Result<Vec<TitleNotHere>, CatalogError> {
    let found = catalog.recommended_not_here(work).await?;
    let Some((kind, value)) = found.due else { return Ok(found.titles) };
    let asked = async {
        let provider = provider(connections).await?;
        let language = language(catalog).await?;
        let related = match waited(provider.related(&kind, &value, &language)).await {
            Ok(related) => related,
            // An answer that can't be read keeps the lists, asked again in
            // a week, not at each showing.
            Err(NotHereError::Provider(ProviderError::Malformed(why))) => {
                tracing::warn!(%work, "the provider's related titles can't be read: {why}");
                catalog.related_tried(work, &value).await?;
                return Ok(false);
            }
            Err(err) => return Err(err),
        };
        // None from TMDB (the title gone from it) writes empty lists, so
        // it isn't asked again at each showing either.
        let related = crate::related::of(related.as_ref()).unwrap_or_default();
        Ok::<_, NotHereError>(catalog.write_related_again(work, &value, &related).await?)
    };
    match asked.await {
        Ok(true) => Ok(catalog.recommended_not_here(work).await?.titles),
        Ok(false) => Ok(found.titles),
        Err(err) => {
            tracing::info!(%work, "recommendations that aren't here can't be asked for again now: {err}");
            Ok(found.titles)
        }
    }
}

/// The poster of the title of `kind` with TMDB's id `tmdb`, by its hash in
/// the blob store: fetched from TMDB through `http` the first time it's
/// asked for, and kept with the reference. `None` when the title isn't
/// kept, is here, has no poster, or it can't be fetched now.
pub async fn poster(
    catalog: &Catalog,
    blobs: &Blobs,
    http: &OutsideClient,
    kind: &str,
    tmdb: &str,
) -> Result<Option<String>, CatalogError> {
    let Some((url, kept)) = catalog.title_poster(kind, tmdb).await? else {
        return Ok(None);
    };
    if let Some(hash) = kept
        && blobs.read_exists(&hash).await
    {
        return Ok(Some(hash));
    }
    let hash = match crate::artwork::keep_picture(http, blobs, &url).await {
        Ok(hash) => hash,
        Err(why) => {
            tracing::debug!("a poster of a title that isn't here can't be fetched: {why}");
            return Ok(None);
        }
    };
    let (kept, gone) = catalog.keep_title_poster(kind, tmdb, &url, &hash).await?;
    blobs.remove_all(&gone, "an old poster").await;
    // A new poster is when old ones pile up: those of references gone
    // stale go, pictures and all; not this one's.
    forget_stale(catalog, blobs, kind, tmdb).await;
    Ok(kept.then_some(hash))
}

/// Forgets the references and credits gone stale, and the posters nothing
/// else keeps ([`Catalog::forget_stale_titles`]). Only tidying, so a
/// failure is logged and left for the next time. Not the title of `kind`
/// and `tmdb`, being shown.
pub async fn forget_stale(catalog: &Catalog, blobs: &Blobs, kind: &str, tmdb: &str) {
    match catalog.forget_stale_titles(kind, tmdb).await {
        Ok(gone) => blobs.remove_all(&gone, "an old poster").await,
        Err(err) => tracing::warn!("titles that aren't here can't be forgotten: {err}"),
    }
}
