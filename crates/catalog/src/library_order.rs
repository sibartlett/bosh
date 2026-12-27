//! Keyset paging in both directions. Only the keys of the filtered set
//! cross from SQLite. Unicode folding and local calendar dates use the
//! same libraries as search and rules, off the async threads
//! (`CpuPool::run_soon`).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};

use context::Zone;
use jobs::CpuPool;
use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, SortKey, WorksAfter, WorksFilter, WorksSort, rules};

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct LibraryOrder {
    sort: WorksSort,
    descending: bool,
    profile: Uuid,
    include_stops: bool,
}

pub enum LibraryPlace {
    Start,
    From(String),
    After(WorksAfter),
    Before(WorksAfter),
}

pub struct LibraryWindow {
    pub rows: Vec<WorksAfter>,
    pub start: usize,
    pub total: usize,
    pub stops: Option<Vec<(String, usize)>>,
}

// One ordered set per catalog. Compare the exact access values bound by
// library_keys, including the libraries used to check shared files.
#[derive(PartialEq, Eq)]
struct Listing {
    version: i64,
    library: Uuid,
    libraries: Option<String>,
    rules: Option<String>,
    order: LibraryOrder,
}

struct Ordered {
    listing: Listing,
    rows: Vec<WorksAfter>,
}

#[derive(Default)]
pub(super) struct LibraryPages {
    kept: Mutex<Option<Arc<Ordered>>>,
}

impl LibraryPages {
    fn get(&self, listing: &Listing) -> Option<Arc<Ordered>> {
        let kept = self.kept.lock().unwrap_or_else(PoisonError::into_inner);
        kept.as_ref().filter(|set| &set.listing == listing).cloned()
    }

    const MAX_BYTES: usize = 8 * 1024 * 1024;

    fn keep(&self, listing: Listing, rows: Vec<WorksAfter>) {
        // Count allocated capacity, including the strings behind the keys.
        let mut bytes = rows.capacity() * size_of::<WorksAfter>()
            + listing.libraries.as_ref().map_or(0, String::capacity)
            + listing.rules.as_ref().map_or(0, String::capacity);
        for row in &rows {
            if bytes > Self::MAX_BYTES {
                return;
            }
            bytes += row.sort_title.capacity();
            if let SortKey::Text(text) = &row.key {
                bytes += text.capacity();
            }
        }
        if bytes <= Self::MAX_BYTES {
            let set = Arc::new(Ordered { listing, rows });
            let old = self.kept.lock().unwrap_or_else(PoisonError::into_inner).replace(set);
            drop(old);
        }
    }
}

impl LibraryOrder {
    pub fn named(name: &str, descending: bool, profile: Uuid) -> Option<Self> {
        rules::RULE_SORTS.contains(&name).then(|| Self {
            sort: rules::works_sort_named(name),
            descending,
            profile,
            include_stops: false,
        })
    }

    /// Count the whole filtered set while making the page for a jump bar.
    pub fn with_stops(self) -> Self {
        Self { include_stops: true, ..self }
    }

    pub fn from(self, value: &str) -> Option<LibraryPlace> {
        let year = value.len() == 4 && value.bytes().all(|c| c.is_ascii_digit());
        let valid = match self.sort {
            WorksSort::Name => matches!(value.as_bytes(), [b'#' | b'A'..=b'Z']),
            WorksSort::Year => year,
            WorksSort::Released | WorksSort::LatestEpisode | WorksSort::Added | WorksSort::LastPlayed => {
                year || context::time::day_number(value).is_some()
            }
            _ => false,
        };
        valid.then(|| LibraryPlace::From(value.to_owned()))
    }

    fn direction(self, order: Ordering) -> Ordering {
        if self.descending { order.reverse() } else { order }
    }

    fn compare(self, a: &WorksAfter, b: &WorksAfter) -> Ordering {
        let titles = || a.sort_title.cmp(&b.sort_title);
        let primary = if self.sort == WorksSort::Name { titles() } else { a.key.sql_cmp(&b.key) };
        // Unrated last in either direction, as for smart collections.
        let unrated = self.sort == WorksSort::RatingAge;
        (unrated && a.key == SortKey::Null)
            .cmp(&(unrated && b.key == SortKey::Null))
            .then(self.direction(primary))
            .then_with(titles)
            .then(a.id.cmp(&b.id))
    }

    fn stop(self, row: &WorksAfter, zone: &Zone, full_date: bool) -> Option<String> {
        let date = match (self.sort, &row.key) {
            (WorksSort::Name, _) => return Some(letter(&row.sort_title).to_string()),
            (WorksSort::Year, SortKey::Int(year)) => return Some(format!("{year:04}")),
            (WorksSort::Released | WorksSort::LatestEpisode, SortKey::Text(date)) => date.clone(),
            (WorksSort::Added | WorksSort::LastPlayed, SortKey::Int(ms)) => zone.date_at(*ms).to_string(),
            _ => return None,
        };
        if full_date { Some(date) } else { date.get(..4).map(str::to_owned) }
    }

    fn has_stops(self) -> bool {
        matches!(
            self.sort,
            WorksSort::Name
                | WorksSort::Year
                | WorksSort::Released
                | WorksSort::LatestEpisode
                | WorksSort::Added
                | WorksSort::LastPlayed
        )
    }

    // In title order, callers have already folded the sort titles.
    fn stops(self, rows: &[WorksAfter], zone: &Zone) -> Vec<(String, usize)> {
        if !self.has_stops() {
            return Vec::new();
        }
        let mut counts = BTreeMap::new();
        if self.sort == WorksSort::Name {
            for c in "#ABCDEFGHIJKLMNOPQRSTUVWXYZ".chars() {
                counts.insert(c.to_string(), 0);
            }
        }
        for row in rows {
            if let Some(stop) = self.stop(row, zone, false) {
                *counts.entry(stop).or_default() += 1;
            }
        }
        let mut stops: Vec<_> = counts.into_iter().collect();
        if self.descending {
            stops.reverse();
        }
        stops
    }

    fn sort_rows(self, rows: &mut [WorksAfter], day: i64) {
        for row in rows.iter_mut() {
            fold_title(&mut row.sort_title);
            if self.sort == WorksSort::Random {
                row.key = SortKey::Int(rules::seed(&row.id.to_string(), self.profile, day) as i64);
            }
        }
        rows.sort_unstable_by(|a, b| self.compare(a, b));
    }

    fn window(self, rows: &[WorksAfter], (place, limit): (LibraryPlace, u32), zone: &Zone) -> LibraryWindow {
        let limit = limit as usize;
        let total = rows.len();
        let forward = |start: usize| (start, total.min(start.saturating_add(limit)));
        let (start, end) = match place {
            LibraryPlace::Start => forward(0),
            LibraryPlace::Before(key) => {
                let end = rows.partition_point(|r| self.compare(r, &key).is_lt());
                (end.saturating_sub(limit), end)
            }
            LibraryPlace::After(key) => forward(rows.partition_point(|r| !self.compare(r, &key).is_gt())),
            LibraryPlace::From(from) => forward(rows.partition_point(|r| {
                let stop = self.stop(r, zone, from.len() == 10);
                self.direction(stop.as_ref().cmp(&Some(&from))).is_lt()
            })),
        };
        let stops = self.include_stops.then(|| self.stops(rows, zone));
        LibraryWindow { total, start, stops, rows: rows[start..end].to_vec() }
    }
}

fn fold_title(title: &mut String) {
    if !title.is_ascii() {
        *title = title.chars().filter_map(crate::search::unaccented).collect();
    }
    if letter(title) == '#' {
        title.insert(0, '#');
    }
}

fn letter(title: &str) -> char {
    title.chars().next().filter(char::is_ascii_alphabetic).map_or('#', |c| c.to_ascii_uppercase())
}

impl Catalog {
    pub async fn library_window(
        &self,
        cpu: &CpuPool,
        access: &Access,
        library: Uuid,
        filter: &WorksFilter,
        order: LibraryOrder,
        page: (LibraryPlace, u32),
    ) -> Result<LibraryWindow, CatalogError> {
        // Only unfiltered orders that depend entirely on stored fields.
        // A commit racing the read can only cause a miss on the next page:
        // take the version before reading, never stamp old rows afterward.
        // If the observer fails, read the keys normally.
        let listing = if *filter == WorksFilter::default()
            && matches!(
                order.sort,
                WorksSort::Name
                    | WorksSort::Year
                    | WorksSort::Released
                    | WorksSort::AudienceRating
                    | WorksSort::CriticRating
                    | WorksSort::RatingAge
            )
            && let Ok(version) = self.db.data_version().await
        {
            Some(Listing {
                version,
                library,
                libraries: access.libraries_json(),
                rules: access.rules_json(),
                order: LibraryOrder { include_stops: false, ..order },
            })
        } else {
            None
        };
        if let Some(set) = listing.as_ref().and_then(|key| self.library_pages.get(key)) {
            let zone = self.context.zone();
            return Ok(cpu.run_soon(move || order.window(&set.rows, page, &zone)).await?);
        }
        let mut rows = self.library_keys(access, library, filter, Some((order.sort, order.profile))).await?;
        let zone = self.context.zone();
        let day = zone.day_at(self.context.now_ms());
        let pages = self.library_pages.clone();
        Ok(cpu
            .run_soon(move || {
                order.sort_rows(&mut rows, day);
                let window = order.window(&rows, page, &zone);
                if let Some(key) = listing {
                    pages.keep(key, rows);
                }
                window
            })
            .await?)
    }

    pub async fn library_letters(
        &self,
        cpu: &CpuPool,
        access: &Access,
        library: Uuid,
        filter: &WorksFilter,
        order: LibraryOrder,
    ) -> Result<Vec<(String, usize)>, CatalogError> {
        if !order.has_stops() {
            return Ok(Vec::new());
        }
        let mut rows = self.library_keys(access, library, filter, Some((order.sort, order.profile))).await?;
        let zone = self.context.zone();
        Ok(cpu
            .run_soon(move || {
                if order.sort == WorksSort::Name {
                    for row in &mut rows {
                        fold_title(&mut row.sort_title);
                    }
                }
                order.stops(&rows, &zone)
            })
            .await?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keep_only_one_order_and_skip_oversized_keys() {
        let pages = LibraryPages::default();
        let listing = |version| Listing {
            version,
            library: Uuid::nil(),
            libraries: None,
            rules: None,
            order: LibraryOrder {
                sort: WorksSort::Released,
                descending: false,
                profile: Uuid::nil(),
                include_stops: false,
            },
        };
        pages.keep(listing(1), Vec::new());
        assert!(pages.get(&listing(1)).is_some());
        assert!(pages.get(&listing(2)).is_none());
        pages.keep(listing(2), Vec::new());
        assert!(pages.get(&listing(1)).is_none());
        let huge = SortKey::Text(String::with_capacity(LibraryPages::MAX_BYTES));
        pages.keep(listing(3), vec![WorksAfter { key: huge, sort_title: String::new(), id: Uuid::nil() }]);
        assert!(pages.get(&listing(3)).is_none());
    }
}
