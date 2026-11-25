//! People's facts (catalog.md#people): a person's biography, dates and
//! birthplace aren't in a work's credits, so they're fetched from the
//! provider the first time their page is opened, as a person waits for it
//! (interactive, scanning.md#providers), in the language of the work they
//! were first credited in.

use std::time::Duration;

use catalog::{Catalog, CatalogError, PersonFacts};
use integrations::{Connections, StoreError};
use metadata_api::ProviderError;
use uuid::Uuid;

/// How long a person's page waits for the provider before it shows what's
/// known without.
pub const PERSON_WAITS_AT_MOST: Duration = Duration::from_secs(5);

#[derive(Debug, thiserror::Error)]
pub enum PersonError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Connections(#[from] StoreError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
    #[error("the provider took too long")]
    TimedOut,
}

/// Fetches `person`'s facts if they haven't been yet, and writes them.
/// True if anything was written; false when there was nothing to fetch, or
/// no provider to ask.
pub async fn fetch_person(catalog: &Catalog, connections: &Connections, person: Uuid) -> Result<bool, PersonError> {
    let Some(wanted) = catalog.person_to_fetch(person).await? else {
        return Ok(false);
    };
    let Some(provider) = crate::provider(connections).await? else {
        return Ok(false);
    };
    if provider.provider() != wanted.provider {
        return Ok(false);
    }
    // A person's text is in the language alone, without a country's form.
    let language = wanted.language.split('-').next().unwrap_or("en").to_ascii_lowercase();
    let found = tokio::time::timeout(PERSON_WAITS_AT_MOST, provider.person(&wanted.provider_id, &language))
        .await
        .map_err(|_| PersonError::TimedOut)??;
    let facts = match found {
        Some(found) => PersonFacts {
            ids: found.ids.into_iter().map(|(p, v)| (p.to_owned(), v)).collect(),
            name: found.name,
            biography: found.biography,
            born: found.born,
            died: found.died,
            birthplace: found.birthplace,
            photo_url: found.photo,
        },
        // The provider doesn't know them now: kept as they are, and not
        // asked again.
        None => match catalog.person(person).await? {
            Some(known) => PersonFacts {
                name: known.name,
                biography: known.biography,
                born: known.born,
                died: known.died,
                birthplace: known.birthplace,
                ..PersonFacts::default()
            },
            None => return Ok(false),
        },
    };
    Ok(catalog.write_person(person, &facts).await?)
}
