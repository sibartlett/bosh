//! Related works (catalog.md#more-like-this): the titles a provider relates
//! a movie or show to come with the work when it's matched or refreshed
//! (TMDB's `recommendations` and `similar`, appended to the call already
//! made). Works matched before they were kept are asked for them on their
//! own, a call each, by the matching job's runs, as credits were
//! ([`relate_in`]): matching runs every few hours, where a refresh runs only
//! when a library's language or country changes.

use catalog::{Catalog, WithoutRelated};
use futures_util::{StreamExt, stream};
use metadata_api::{MetadataProvider, ProviderError};
use uuid::Uuid;

use crate::{AT_ONCE, BATCH, MatchError, Matched};

/// A provider's related lists, as the catalog writes them.
pub(crate) fn of(related: Option<&metadata_api::Related>) -> Option<catalog::Related> {
    related.map(|r| catalog::Related { recommended: r.recommended.clone(), similar: r.similar.clone() })
}

/// Asks the provider for the related lists of the movies and shows in
/// `library` matched before they were kept, and writes them: one it has
/// nothing for, or whose answer can't be read, is written with none, so
/// it isn't asked again. They only rank what's like a work, so a failure
/// (the provider down) ends this library's backfill without failing the
/// run: the next run asks again from the first not written.
pub(crate) async fn relate_in(
    catalog: &Catalog,
    provider: &dyn MetadataProvider,
    library: Uuid,
    stop: &impl Fn() -> bool,
    matched: &mut Matched,
) -> Result<(), MatchError> {
    let own = provider.provider();
    let mut after = None;
    loop {
        if stop() {
            matched.stopped = true;
            return Ok(());
        }
        let works = catalog.works_without_related(library, own, after, BATCH).await?;
        let Some(last) = works.last() else {
            return Ok(());
        };
        after = Some(last.id);
        let works: &[WithoutRelated] = &works;
        let answers: Vec<(usize, Result<Option<metadata_api::Related>, ProviderError>)> = stream::iter(0..works.len())
            .map(|n| async move {
                match works.get(n) {
                    Some(work) => (n, provider.related(&work.kind, &work.value).await),
                    None => (n, Ok(None)),
                }
            })
            .buffer_unordered(AT_ONCE)
            .collect()
            .await;
        let mut failed = None;
        let mut written = Vec::with_capacity(answers.len());
        for (n, answer) in answers {
            let Some(work) = works.get(n) else { continue };
            let related = match answer {
                Ok(related) => related,
                Err(ProviderError::Malformed(why)) => {
                    tracing::warn!(work = %work.id, "the provider's related titles can't be read: {why}");
                    None
                }
                Err(err) => {
                    failed = failed.or(Some(err));
                    continue;
                }
            };
            written.push((work.clone(), of(related.as_ref()).unwrap_or_default()));
        }
        if !written.is_empty() {
            matched.related += catalog.write_related_asked(own, &written).await?;
        }
        if let Some(err) = failed {
            tracing::warn!(%library, "related titles can't be read from the provider now: {err}");
            return Ok(());
        }
    }
}
