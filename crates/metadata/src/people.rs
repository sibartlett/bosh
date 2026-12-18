//! People's facts (catalog.md#people): a person's biography, dates and
//! birthplace aren't in a work's credits, so they're fetched from the
//! provider the first time their page is opened, as a person waits for it
//! (interactive, scanning.md#providers), in the language of the work they
//! were first credited in. With titles that aren't here shown, their other
//! credits come in the same call.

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

/// Fetches `person`'s facts if they haven't been yet, and, with `titles`,
/// the titles they're credited in when those are due (never fetched, or
/// over a week ago), in the same call (automation.md#titles-that-arent-here);
/// writes what came. True if anything was written; false when there was
/// nothing to fetch, or no provider to ask.
pub async fn fetch_person(
    catalog: &Catalog,
    connections: &Connections,
    person: Uuid,
    titles: bool,
) -> Result<bool, PersonError> {
    let facts_due = catalog.person_to_fetch(person).await?;
    let titles_due = if titles { catalog.person_titles_due(person).await? } else { None };
    let (provider_id, language) = match (&facts_due, &titles_due) {
        (Some(wanted), _) => (&wanted.provider_id, &wanted.language),
        (None, Some(due)) => (&due.tmdb, &due.language),
        (None, None) => return Ok(false),
    };
    let Some(provider) = crate::provider(connections).await? else {
        return Ok(false);
    };
    if provider.provider() != "tmdb" {
        return Ok(false);
    }
    // A person's text is in the language alone, without a country's form.
    let language = language.split('-').next().unwrap_or("en").to_ascii_lowercase();
    let (found, credits) = if titles_due.is_some() {
        match waited(provider.person_with_titles(provider_id, &language)).await? {
            Some((found, credits)) => (Some(found), Some(credits)),
            // TMDB doesn't know them now: no titles, until asked again.
            None => (None, Some(Vec::new())),
        }
    } else {
        (waited(provider.person(provider_id, &language)).await?, None)
    };
    let mut written = false;
    let facts = match found {
        Some(found) => Some(facts_of(found)),
        // The provider doesn't know them now: kept as they are, and not
        // asked again.
        None if facts_due.is_some() => catalog.person(person).await?.map(|known| PersonFacts {
            name: known.name,
            biography: known.biography,
            born: known.born,
            died: known.died,
            birthplace: known.birthplace,
            ..PersonFacts::default()
        }),
        None => None,
    };
    if let Some(facts) = facts {
        written |= catalog.write_person(person, &facts).await?;
    }
    if let Some(credits) = credits {
        let credits: Vec<_> = credits
            .iter()
            .map(|t| (crate::not_here::new_title(&t.title), t.role.to_owned(), t.character.clone().unwrap_or_default()))
            .collect();
        catalog.write_person_titles(person, &credits).await?;
        written = true;
    }
    Ok(written)
}

/// `asked`, waiting [`PERSON_WAITS_AT_MOST`] at most.
async fn waited<T>(asked: impl Future<Output = metadata_api::Result<T>>) -> Result<T, PersonError> {
    Ok(tokio::time::timeout(PERSON_WAITS_AT_MOST, asked).await.map_err(|_| PersonError::TimedOut)??)
}

/// What the catalog writes of a person, as the provider gives them.
fn facts_of(found: metadata_api::Person) -> PersonFacts {
    PersonFacts {
        ids: found.ids.into_iter().map(|(p, v)| (p.to_owned(), v)).collect(),
        name: found.name,
        biography: found.biography,
        born: found.born,
        died: found.died,
        birthplace: found.birthplace,
        photo_url: found.photo,
    }
}
