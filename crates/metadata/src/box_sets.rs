//! Box sets' parts, name, summary and pictures from the provider
//! ([catalog.md](../../../specs/catalog.md#box-sets)): asked for each box
//! set a film's metadata named since it was last asked (as its films are
//! matched and refreshed), in the language of the first movie library
//! holding one of its films. Its pictures are then fetched as a work's
//! are ([`crate::artwork`]).

use std::collections::HashMap;

use catalog::{BoxSetInfo, BoxSetPartInfo, Catalog, CatalogError};
use metadata_api::{MetadataProvider, ProviderError};
use uuid::Uuid;

/// Box sets read at once.
const BATCH: u32 = 50;

/// Reads the parts of the box sets waiting for them, telling `announcer`
/// of each written, and counting them in `written`: those before a
/// provider's failure too, which ends the run, the rest waiting for the
/// next. Whether `stop` ended it with some still to read.
pub(crate) async fn fetch_box_sets(
    catalog: &Catalog,
    provider: &dyn MetadataProvider,
    stop: &impl Fn() -> bool,
    announcer: &crate::Announcer,
    written: &mut usize,
) -> Result<bool, BoxSetsError> {
    let mut languages: HashMap<Uuid, Option<String>> = HashMap::new();
    // Each set is asked once a run, whatever it answers: the run goes on
    // past the last one it read.
    let mut after = None;
    loop {
        let sets = catalog.box_sets_to_fetch(provider.provider(), after, BATCH).await?;
        let Some(last) = sets.last() else {
            return Ok(false);
        };
        after = Some(last.id);
        for set in sets {
            if stop() {
                return Ok(true);
            }
            let language = match languages.get(&set.library) {
                Some(language) => language.clone(),
                None => {
                    let language =
                        catalog.library(set.library).await?.map(|d| crate::provider_language(&d.language, &d.country));
                    languages.insert(set.library, language.clone());
                    language
                }
            };
            let Some(language) = language else { continue };
            match provider.box_set(&set.provider_id, &language).await {
                Ok(Some(found)) => {
                    let info = BoxSetInfo {
                        name: found.name,
                        summary: found.summary,
                        posters: found.posters,
                        backdrops: found.backdrops,
                        parts: found
                            .parts
                            .into_iter()
                            .map(|(id, title, date)| BoxSetPartInfo { id, title, date })
                            .collect(),
                    };
                    if catalog.write_box_set_info(set.id, set.stale, &info).await? {
                        *written += 1;
                        announcer.send(crate::WorksChange::BoxSet(set.id));
                    }
                }
                Ok(None) => catalog.box_set_not_found(set.id, set.stale).await?,
                Err(ProviderError::Malformed(why)) => {
                    tracing::warn!(box_set = %set.id, "the provider's answer can't be read: {why}");
                    catalog.box_set_not_found(set.id, set.stale).await?;
                }
                Err(err) => return Err(err.into()),
            }
        }
    }
}

/// Why box sets couldn't be read.
#[derive(Debug, thiserror::Error)]
pub enum BoxSetsError {
    #[error(transparent)]
    Catalog(#[from] CatalogError),
    #[error(transparent)]
    Provider(#[from] ProviderError),
}
