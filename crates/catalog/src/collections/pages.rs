//! Opening a collection already reads its works in order to add up their
//! run times. Keep the beginning of that order for the pages that follow.
//! Never keep cards, artwork or a decision about whether to show the list.

use std::sync::{Arc, Mutex, PoisonError};

use super::{
    Access, Catalog, CatalogError, Collection, CollectionPlace, CollectionWorks, FixedWork, RulePlace, SortKey, Uuid,
    ids_of,
};

// One collection, enough for eight 120-work pages. A very long title or
// sort key ends the prefix early rather than keeping arbitrary text.
const PLACES: usize = 1024;
const TEXT_BYTES: usize = 512 * 1024;

pub(crate) type Pages = Mutex<Option<Arc<Beginning>>>;

pub(crate) struct Beginning {
    collection: Collection,
    access: Access,
    profile: Uuid,
    version: i64,
    day: (String, i64),
    total: i64,
    places: Vec<CollectionPlace>,
}

impl CollectionPlace {
    fn id(&self) -> Uuid {
        match self {
            Self::Fixed { id, .. } | Self::Rule(RulePlace::Shuffled { id, .. }) => *id,
            Self::Rule(RulePlace::Sorted(row)) => row.id,
        }
    }

    fn text_bytes(&self) -> usize {
        let bytes = |key: &SortKey| match key {
            SortKey::Text(text) => text.capacity(),
            _ => 0,
        };
        match self {
            Self::Fixed { keys, .. } => keys.iter().map(bytes).sum(),
            Self::Rule(RulePlace::Sorted(row)) => row.sort_title.capacity() + bytes(&row.key),
            Self::Rule(RulePlace::Shuffled { .. }) => 0,
        }
    }
}

impl Beginning {
    fn page(&self, after: Option<&CollectionPlace>, wanted: usize) -> Option<CollectionWorks> {
        // An absent or changed place belongs to the usual keyset query.
        let start = match after {
            Some(place) => self.places.iter().position(|p| p == place)? + 1,
            None => 0,
        };
        let total = usize::try_from(self.total).ok()?;
        let end = start.saturating_add(wanted).min(total);
        let page = self.places.get(start..end)?;
        let next = if end < total { page.last().cloned() } else { None };
        Some(CollectionWorks { items: page.iter().map(CollectionPlace::id).collect(), total: self.total, next })
    }
}

impl Catalog {
    fn collection_day(&self) -> (String, i64) {
        let zone = self.context.zone();
        (zone.name().to_owned(), zone.day_at(self.context.now_ms()))
    }

    pub(super) async fn kept_page(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
        after: Option<&CollectionPlace>,
        wanted: usize,
    ) -> Option<CollectionWorks> {
        let kept = self.collection_pages.lock().unwrap_or_else(PoisonError::into_inner).clone()?;
        if kept.profile != profile
            || &kept.access != access
            || &kept.collection != collection
            || self.db.data_version().await.ok()? != kept.version
            || self.collection_day() != kept.day
        {
            return None;
        }
        kept.page(after, wanted)
    }

    pub(crate) async fn works_for_detail(
        &self,
        access: &Access,
        profile: Uuid,
        collection: &Collection,
    ) -> Result<(Vec<Uuid>, i64), CatalogError> {
        // Sample before the reads. A commit during them must invalidate
        // the result too. The calendar affects dates, watch state and shuffles.
        let version = self.db.data_version().await.ok();
        let day = self.collection_day();
        let (ids, total, mut places) = if collection.rule.is_some() {
            let (rows, total) = self.placed_works(access, profile, collection, None, 0, u32::MAX).await?;
            let shuffled = collection.shared_order().is_none();
            let places = rows
                .iter()
                .take(PLACES)
                .enumerate()
                .map(|(n, row)| {
                    let place = if shuffled {
                        RulePlace::Shuffled { at: u32::try_from(n + 1).ok()?, id: row.id }
                    } else {
                        RulePlace::Sorted(row.place.clone()?)
                    };
                    Some(CollectionPlace::Rule(place))
                })
                .collect::<Option<Vec<_>>>()
                .unwrap_or_default();
            (ids_of(rows), total, places)
        } else {
            let rows = self.fixed_works(access, collection.id, collection.library, &collection.sort).await?;
            let total = i64::try_from(rows.len()).unwrap_or(i64::MAX);
            let places = rows.iter().take(PLACES).map(FixedWork::place).collect();
            (rows.into_iter().map(|w| w.id).collect(), total, places)
        };
        if let Some(version) = version
            && day == self.collection_day()
        {
            let mut bytes = 0;
            let count = places
                .iter()
                .take_while(|p| {
                    bytes += p.text_bytes();
                    bytes <= TEXT_BYTES
                })
                .count();
            places.truncate(count);
            let kept = Arc::new(Beginning {
                collection: collection.clone(),
                access: access.clone(),
                profile,
                version,
                day,
                total,
                places,
            });
            let old = self.collection_pages.lock().unwrap_or_else(PoisonError::into_inner).replace(kept);
            drop(old);
        }
        Ok((ids, total))
    }
}
