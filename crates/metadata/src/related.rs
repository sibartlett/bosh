//! Related works (catalog.md#more-like-this): the titles a provider relates
//! a movie or show to come with the work when it's matched or refreshed
//! (TMDB's `recommendations` and `similar`, appended to the call already
//! made). Works whose answer left them out are asked for them on their own,
//! a call each, by the matching job's runs ([`relate_in`]): matching runs
//! every few hours, where a refresh runs only
//! when a library's language or country changes.

use catalog::{Catalog, WithoutRelated};
use metadata_api::{MetadataProvider, ProviderError};
use uuid::Uuid;

use crate::{BATCH, Batches, MatchError, Matched};

/// A provider's related lists, as the catalog writes them.
pub(crate) fn of(related: Option<&metadata_api::Related>) -> Option<catalog::Related> {
    related.map(|r| catalog::Related {
        recommended: r.recommended.clone(),
        similar: r.similar.clone(),
        titles: r.recommended_titles.iter().map(crate::not_here::new_title).collect(),
    })
}

/// Asks the provider for the related lists of the movies and shows in
/// `library` that lack them ([`Catalog::works_without_related`]), and writes them: one it has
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
    // Their references are kept as they come (catalog's `Kept::Known`):
    // asked in the server's language, as everywhere else.
    let language = crate::not_here::language(catalog).await?;
    let language = language.as_str();
    let mut batches = Batches::default();
    let read = |after| catalog.works_without_related(library, own, after, BATCH);
    let ask = |work: WithoutRelated| async move {
        let answer = provider.related(&work.kind, &work.value, language).await;
        (work, answer)
    };
    while let Some(answers) = batches.next(stop, matched, read, |work| work.id, ask).await? {
        let mut failed = None;
        let mut written = Vec::with_capacity(answers.len());
        for (work, answer) in answers {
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
            let related = of(related.as_ref()).unwrap_or_default();
            written.push((work, related));
        }
        if !written.is_empty() {
            matched.related += catalog.write_related_asked(own, &written).await?;
        }
        if let Some(err) = failed {
            tracing::warn!(%library, "related titles can't be read from the provider now: {err}");
            return Ok(());
        }
    }
    Ok(())
}
