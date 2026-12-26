//! Keyset paging in both directions. Only the keys of the filtered set
//! cross from SQLite. Unicode folding and local calendar dates use the
//! same libraries as search and rules, off the async threads
//! (`CpuPool::run_soon`).

use std::cmp::Ordering;
use std::collections::BTreeMap;

use context::Zone;
use jobs::CpuPool;
use uuid::Uuid;

use crate::{Access, Catalog, CatalogError, SortKey, WorksAfter, WorksFilter, WorksSort, rules};

#[derive(Clone, Copy)]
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

    fn window(
        self,
        mut rows: Vec<WorksAfter>,
        place: LibraryPlace,
        limit: usize,
        zone: Zone,
        day: i64,
    ) -> LibraryWindow {
        for row in &mut rows {
            fold_title(&mut row.sort_title);
            if self.sort == WorksSort::Random {
                row.key = SortKey::Int(rules::seed(&row.id.to_string(), self.profile, day) as i64);
            }
        }
        rows.sort_unstable_by(|a, b| self.compare(a, b));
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
                let stop = self.stop(r, &zone, from.len() == 10);
                self.direction(stop.as_ref().cmp(&Some(&from))).is_lt()
            })),
        };
        let stops = self.include_stops.then(|| self.stops(&rows, &zone));
        LibraryWindow { total, start, stops, rows: rows.drain(start..end).collect() }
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
        let rows = self.library_keys(access, library, filter, Some((order.sort, order.profile))).await?;
        let zone = self.context.zone();
        let day = zone.day_at(self.context.now_ms());
        Ok(cpu.run_soon(move || order.window(rows, page.0, page.1 as usize, zone, day)).await?)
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
