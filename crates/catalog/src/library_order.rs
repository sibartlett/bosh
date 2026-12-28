//! Keyset paging in both directions. Only the keys of the filtered set
//! cross from SQLite. Unicode folding and local calendar dates use the
//! same libraries as search and rules, off the async threads
//! (`CpuPool::run_soon`).

use std::cmp::Ordering;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError, Weak};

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

// Match the exact access values bound by library_keys, including the
// libraries used to check shared files. Bind this same date in SQL so a
// midnight or zone change while waiting can't put rows under the wrong day.
#[derive(PartialEq, Eq)]
struct Listing {
    version: i64,
    library: Uuid,
    libraries: Option<String>,
    rules: Option<String>,
    filter: WorksFilter,
    today: String,
    order: LibraryOrder,
}

struct Entry {
    listing: Listing,
    rows: tokio::sync::OnceCell<Arc<Ordered>>,
}

struct Ordered {
    rows: Vec<WorksAfter>,
    bytes: usize,
    stops: OnceLock<(Vec<(String, usize)>, usize)>,
}

impl Ordered {
    fn new(listing: &Listing, rows: Vec<WorksAfter>) -> Self {
        let mut bytes = rows.capacity() * size_of::<WorksAfter>()
            + listing.libraries.as_ref().map_or(0, String::capacity)
            + listing.rules.as_ref().map_or(0, String::capacity)
            + listing.filter.genre.as_ref().map_or(0, String::capacity)
            + listing.today.capacity();
        for row in &rows {
            if bytes > LibraryPages::MAX_BYTES {
                break;
            }
            bytes += row.sort_title.capacity();
            if let SortKey::Text(text) = &row.key {
                bytes += text.capacity();
            }
        }
        Self { rows, bytes, stops: OnceLock::new() }
    }
}

#[derive(Default)]
struct Slot {
    current: Weak<Entry>,
    kept: Option<(Arc<Entry>, usize)>,
}

impl Slot {
    fn find(&self, listing: &Listing) -> Option<Arc<Entry>> {
        // The replacement may still be loading or have been canceled.
        if let Some((entry, _)) = &self.kept
            && &entry.listing == listing
        {
            return Some(entry.clone());
        }
        self.current.upgrade().filter(|entry| &entry.listing == listing)
    }
}

#[derive(Default)]
pub(super) struct LibraryPages {
    // Switching a filter off shouldn't force a second full sort.
    // Both slots share the same budget.
    slots: Mutex<[Slot; 2]>,
}

impl Listing {
    fn slot(&self) -> usize {
        usize::from(self.filter != WorksFilter::default())
    }
}

impl LibraryPages {
    const MAX_BYTES: usize = 8 * 1024 * 1024;

    fn find(&self, listing: &Listing) -> Option<Arc<Entry>> {
        let slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        slots[listing.slot()].find(listing)
    }

    fn entry(&self, listing: Listing) -> Arc<Entry> {
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = &mut slots[listing.slot()];
        if let Some(entry) = slot.find(&listing) {
            return entry;
        }
        let entry = Arc::new(Entry { listing, rows: Default::default() });
        slot.current = Arc::downgrade(&entry);
        entry
    }

    fn keep_with_stops(&self, entry: &Arc<Entry>, ordered: &Ordered, zone: &Zone) -> Vec<(String, usize)> {
        let (stops, _) = ordered.stops.get_or_init(|| {
            let stops = entry.listing.order.stops(&ordered.rows, zone);
            let bytes = stops.capacity() * size_of::<(String, usize)>()
                + stops.iter().map(|(value, _)| value.capacity()).sum::<usize>();
            (stops, bytes)
        });
        self.keep(entry, ordered);
        stops.clone()
    }

    // Only keep a completed read. If another request replaced it in
    // the meantime, finish for the original readers alone.
    fn keep(&self, entry: &Arc<Entry>, ordered: &Ordered) {
        let i = entry.listing.slot();
        let mut slots = self.slots.lock().unwrap_or_else(PoisonError::into_inner);
        let bytes = ordered.bytes + ordered.stops.get().map_or(0, |(_, size)| *size);
        if let Some((kept, size)) = &slots[i].kept
            && Arc::ptr_eq(kept, entry)
        {
            if *size == bytes {
                return;
            }
        } else if !slots[i].current.ptr_eq(&Arc::downgrade(entry)) {
            return;
        }
        let old = slots[i].kept.take();
        let mut evicted = None;
        if bytes <= Self::MAX_BYTES {
            let other = &mut slots[1 - i].kept;
            if other.as_ref().is_some_and(|(set, size)| {
                set.listing.version != entry.listing.version || bytes + size > Self::MAX_BYTES
            }) {
                evicted = other.take();
            }
            slots[i].kept = Some((entry.clone(), bytes));
        }
        drop(slots);
        drop((old, evicted));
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
        if self.sort == WorksSort::Name {
            return self.direction(titles()).then_with(|| a.id.cmp(&b.id));
        }
        // Unrated last in either direction, as for smart collections.
        let unrated = self.sort == WorksSort::RatingAge;
        (unrated && a.key == SortKey::Null)
            .cmp(&(unrated && b.key == SortKey::Null))
            .then(self.direction(a.key.sql_cmp(&b.key)))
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
        let mut stops: Vec<_> = if self.sort == WorksSort::Name {
            // The bar always has the same 27 stops, including empty ones.
            // Allocate a string per stop only after counting the titles.
            let mut counts = [0; 27];
            for row in rows {
                let index = match letter(&row.sort_title) {
                    '#' => 0,
                    c => 1 + usize::from(c as u8 - b'A'),
                };
                counts[index] += 1;
            }
            "#ABCDEFGHIJKLMNOPQRSTUVWXYZ".bytes().map(|b| char::from(b).to_string()).zip(counts).collect()
        } else {
            let mut counts = BTreeMap::new();
            for row in rows {
                if let Some(stop) = self.stop(row, zone, false) {
                    *counts.entry(stop).or_default() += 1;
                }
            }
            counts.into_iter().collect()
        };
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

    fn window(
        self,
        rows: &[WorksAfter],
        (place, limit): (LibraryPlace, u32),
        zone: &Zone,
        stops: Option<Vec<(String, usize)>>,
    ) -> LibraryWindow {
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
    async fn listing(
        &self,
        access: &Access,
        library: Uuid,
        filter: &WorksFilter,
        order: LibraryOrder,
    ) -> Option<Listing> {
        if !matches!(
            order.sort,
            WorksSort::Name
                | WorksSort::Year
                | WorksSort::Released
                | WorksSort::AudienceRating
                | WorksSort::CriticRating
                | WorksSort::RatingAge
        ) {
            return None;
        }
        // Never stamp old keys with a version sampled after the read.
        let version = self.db.library_version().await.ok()?;
        Some(Listing {
            version,
            library,
            libraries: access.libraries_json(),
            rules: access.rules_json(),
            filter: filter.clone(),
            today: self.context.today(),
            order: LibraryOrder { include_stops: false, ..order },
        })
    }

    pub async fn library_window(
        &self,
        cpu: &CpuPool,
        access: &Access,
        library: Uuid,
        filter: &WorksFilter,
        order: LibraryOrder,
        page: (LibraryPlace, u32),
    ) -> Result<LibraryWindow, CatalogError> {
        let sort = Some((order.sort, order.profile));
        let Some(listing) = self.listing(access, library, filter, order).await else {
            let mut rows = self.library_keys(access, library, filter, sort, &self.context.today()).await?;
            let zone = self.context.zone();
            let day = zone.day_at(self.context.now_ms());
            return Ok(cpu
                .run_soon(move || {
                    order.sort_rows(&mut rows, day);
                    let stops = order.include_stops.then(|| order.stops(&rows, &zone));
                    order.window(&rows, page, &zone, stops)
                })
                .await?);
        };
        let entry = self.library_pages.entry(listing);
        // A canceled or failed initializer leaves the cell empty. A
        // waiting caller can retry without holding a reader or CPU turn.
        let ordered = entry
            .rows
            .get_or_try_init(|| async {
                let mut rows = self.library_keys(access, library, filter, sort, &entry.listing.today).await?;
                let entry = entry.clone();
                let day = self.context.zone().day_at(self.context.now_ms());
                cpu.run_soon(move || {
                    order.sort_rows(&mut rows, day);
                    Arc::new(Ordered::new(&entry.listing, rows))
                })
                .await
                .map_err(CatalogError::from)
            })
            .await?
            .clone();
        let pages = self.library_pages.clone();
        let zone = self.context.zone();
        Ok(cpu
            .run_soon(move || {
                let stops = if order.include_stops {
                    Some(pages.keep_with_stops(&entry, &ordered, &zone))
                } else {
                    pages.keep(&entry, &ordered);
                    None
                };
                order.window(&ordered.rows, page, &zone, stops)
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
        if let Some(listing) = self.listing(access, library, filter, order).await
            && let Some(entry) = self.library_pages.find(&listing)
            && let Some(ordered) = entry.rows.get().cloned()
        {
            let pages = self.library_pages.clone();
            let zone = self.context.zone();
            return Ok(cpu.run_soon(move || pages.keep_with_stops(&entry, &ordered, &zone)).await?);
        }
        let mut rows = self
            .library_keys(access, library, filter, Some((order.sort, order.profile)), &self.context.today())
            .await?;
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

    fn listing(version: i64, available: bool) -> Listing {
        Listing {
            version,
            library: Uuid::nil(),
            libraries: None,
            rules: None,
            filter: WorksFilter { available, ..WorksFilter::default() },
            today: "2026-11-18".into(),
            order: LibraryOrder {
                sort: WorksSort::Name,
                descending: false,
                profile: Uuid::nil(),
                include_stops: false,
            },
        }
    }

    // The same 50,000 short titles and ties as tools/library-bench.py.
    // Keep allocation of the input outside the three timers.
    #[test]
    #[ignore = "local timings on synthetic library keys"]
    #[allow(clippy::disallowed_methods, clippy::print_stdout)]
    fn title_order_costs() {
        use std::time::Instant;

        let order = listing(1, false).order;
        let zone = Zone::utc();
        for _ in 0..20 {
            let mut rows: Vec<_> = (1..=50_000_u32)
                .map(|n| WorksAfter {
                    id: Uuid::from_u128(u128::from(n) * 4),
                    sort_title: format!("{}{:05}", char::from(b'A' + ((n / 7) % 26) as u8), n / 7),
                    key: SortKey::Null,
                })
                .collect();
            let start = Instant::now();
            for row in &mut rows {
                fold_title(&mut row.sort_title);
            }
            let folded = Instant::now();
            rows.sort_unstable_by(|a, b| order.compare(a, b));
            let sorted = Instant::now();
            let counts = order.stops(&rows, &zone);
            let counted = Instant::now();
            assert_eq!(counts.iter().map(|(_, n)| n).sum::<usize>(), rows.len());
            println!(
                "fold/sort/count us: {} {} {}",
                (folded - start).as_micros(),
                (sorted - folded).as_micros(),
                (counted - sorted).as_micros()
            );
        }
    }

    #[test]
    fn both_orders_and_counts_share_one_limit() {
        let pages = LibraryPages::default();
        let keep = |filtered, bytes| {
            let entry = pages.entry(listing(1, filtered));
            let ordered = Ordered { rows: vec![], bytes, stops: OnceLock::new() };
            pages.keep(&entry, &ordered);
        };
        keep(false, LibraryPages::MAX_BYTES - 10);
        keep(true, 10);
        assert!(pages.find(&listing(1, false)).is_some());
        assert!(pages.find(&listing(1, true)).is_some());
        let entry = pages.entry(listing(1, true));
        let ordered = Ordered { rows: vec![], bytes: 10, stops: OnceLock::new() };
        assert_eq!(pages.keep_with_stops(&entry, &ordered, &Zone::utc()).len(), 27);
        assert!(pages.find(&listing(1, false)).is_none());
        let huge = SortKey::Text(String::with_capacity(LibraryPages::MAX_BYTES));
        let rows = vec![WorksAfter { key: huge, sort_title: String::new(), id: Uuid::nil() }];
        pages.keep(&entry, &Ordered::new(&entry.listing, rows));
        drop(entry);
        assert!(pages.find(&listing(1, true)).is_none());
    }

    #[tokio::test]
    async fn canceled_replacement_leaves_matching_pages_and_counts_available() {
        let pages = LibraryPages::default();
        let kept = pages.entry(listing(1, true));
        let ordered = kept.rows.get_or_init(|| async { Arc::new(Ordered::new(&kept.listing, vec![])) }).await;
        pages.keep_with_stops(&kept, ordered, &Zone::utc());
        let mut different = listing(1, true);
        different.filter.genre = Some("Drama".into());
        let replacement = pages.entry(different);
        assert!(!Arc::ptr_eq(&kept, &replacement));
        drop(replacement);
        assert!(pages.find(&listing(1, true)).is_some_and(|entry| Arc::ptr_eq(&entry, &kept)));
        assert!(Arc::ptr_eq(&pages.entry(listing(1, true)), &kept));
        assert!(pages.find(&listing(2, true)).is_none());
    }

    #[tokio::test]
    async fn overlapping_reads_retry_after_cancellation_or_error_and_cannot_replace_a_newer_read() {
        let pages = LibraryPages::default();
        let first = pages.entry(listing(1, true));
        let waiting = pages.entry(listing(1, true));
        assert!(Arc::ptr_eq(&first, &waiting));
        use futures_util::FutureExt;
        let mut load = Box::pin(first.rows.get_or_init(std::future::pending));
        assert!(load.as_mut().now_or_never().is_none());
        let mut retry = Box::pin(waiting.rows.get_or_try_init(|| async { Err(()) }));
        assert!(retry.as_mut().now_or_never().is_none());
        drop(load);
        assert!(retry.await.is_err());
        let newer = pages.entry(listing(2, true));
        let rows = waiting.rows.get_or_init(|| async { Arc::new(Ordered::new(&waiting.listing, vec![])) }).await;
        pages.keep(&waiting, rows);
        assert!(Arc::ptr_eq(&newer, &pages.entry(listing(2, true))));
    }
}
