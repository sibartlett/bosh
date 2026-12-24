//! A search for several types at once (jellyfin.md#browsing), as Roku's app
//! and jellyfin-web make it: titles with collections, box sets, playlists
//! and channels, which are each found where they're kept and are answered
//! as one list. The apps sort it into rows by type.
//!
//! Roku's app asks for the first hundred and no more, so each hundred
//! places are shared out among the types that have something left
//! ([`SHARES`]). Where one starts depends on how many there are of each, not
//! on the page asked for, so pages of any length neither repeat nor skip
//! one. Jellyfin shares nothing out: it lists the nearest matches first,
//! whatever their type.

use std::collections::HashSet;

use catalog::WorksSort;

use crate::browse;
use crate::client::Q;
use crate::ids::parse;
use crate::items::{self, Item, Listing, QueryResult};
use crate::lists::{self, Listed};
use crate::live_tv::{self, Asks};
use crate::{Caller, Jellyfin, JfResult};

/// The titles, the collections and box sets, the playlists, and the
/// channels: how many of each come in turn. What one doesn't fill goes to
/// the next.
const SHARES: [usize; 4] = [70, 10, 10, 10];

/// So many of the part at this place in [`SHARES`].
type Run = (usize, usize);

/// The page of `limit` from `start` of a list of these `totals`: how many of
/// each part come before it, and what it holds, in order.
fn page(totals: [usize; 4], start: usize, limit: usize) -> ([usize; 4], Vec<Run>) {
    let (mut before, mut left, mut runs) = ([0; 4], totals, Vec::new());
    let (mut skip, mut take) = (start, limit);
    while take > 0 && left.iter().any(|left| *left > 0) {
        // The last with any left has all the places there are.
        let alone = left.iter().filter(|left| **left > 0).count() == 1;
        for (part, share) in SHARES.into_iter().enumerate() {
            let here = if alone { left[part] } else { share.min(left[part]) };
            let passed = here.min(skip);
            let held = (here - passed).min(take);
            left[part] -= here;
            before[part] += passed;
            skip -= passed;
            take -= held;
            if held > 0 {
                runs.push((part, held));
            }
        }
    }
    (before, runs)
}

/// How many `runs` hold of `part`.
fn held(runs: &[Run], part: usize) -> usize {
    runs.iter().filter(|(of, _)| *of == part).map(|(_, held)| held).sum()
}

/// What `found` is, or nothing where it can't be read: one type's trouble
/// leaves the others found.
fn or_none<T: Default>(what: &str, found: JfResult<T>) -> T {
    found.unwrap_or_else(|err| {
        tracing::warn!("a search's {what} can't be read, so only the rest is found: {err:?}");
        T::default()
    })
}

/// `/Items` with a `SearchTerm` and an `IncludeItemTypes` of several, one of
/// them `BoxSet`, `Playlist` or `TvChannel`: `None` for anything else.
pub(crate) async fn search(jellyfin: &Jellyfin, caller: &Caller, q: &Q) -> JfResult<Option<QueryResult<Listing>>> {
    let types = q.list("IncludeItemTypes");
    let live = types.iter().any(|t| items::live_kind(t) == Some("tvchannel"));
    let lists = types.iter().any(|t| ["BoxSet", "Playlist"].iter().any(|list| t.eq_ignore_ascii_case(list)));
    let several = types.len() > 1 && (live || lists);
    if !several || items::search_term(q).is_none() || !q.list("Ids").is_empty() {
        return Ok(None);
    }
    let (start, limit) = (items::start_index(q), items::page_limit(q));
    // One shuffle for every type, by where this page starts, not where it
    // does in each. What's excluded has its place in it, and is left out of
    // the page alone: an app that excludes what it has shown would else find
    // the types shared out differently, and miss some. So as many more are
    // read.
    let shuffled = browse::sorts_of(q).iter().any(|(sort, _)| *sort == WorksSort::Random);
    let mut except = HashSet::new();
    let mut whole = None;
    if shuffled {
        browse::seed_for(jellyfin, caller, q);
        except.extend(lists::ids_of(q, "ExcludeItemIds"));
        whole = Some(q.without(&["ExcludeItemIds"]));
    }
    let q = whole.as_ref().unwrap_or(q);
    let read = (limit + except.len()).min(items::LIMIT_AT_MOST);

    let asked = if live { or_none("channels", Asks::of(jellyfin, q).await) } else { None };
    let channels_from = async |first: usize, many: usize| {
        let Some(asked) = &asked else { return (Vec::new(), 0) };
        let page = (u32::try_from(first).unwrap_or(u32::MAX), u32::try_from(many).unwrap_or(u32::MAX));
        let found = live_tv::list_channels(jellyfin, caller, asked, page).await;
        or_none("channels", found.map(QueryResult::into_parts))
    };
    // One channel is read as they're counted: where the guide can't be read
    // they aren't counted, on a page with none of them either, so every page
    // shares its places out alike.
    let ([collections, box_sets, playlists], (_, channels)) =
        tokio::join!(lists::of_types(jellyfin, caller, q), channels_from(0, 1));
    let mut sets = or_none("collections", collections);
    sets.extend(or_none("box sets", box_sets));
    let sets = Listed::of(jellyfin, caller, sets, q);
    let playlists = Listed::of(jellyfin, caller, or_none("playlists", playlists), q);

    // How many titles there are is known once they're read. Until there are
    // no more of them the pages are the same however many that is, and past
    // that none are found.
    let (before, runs) = page([usize::MAX, sets.total(), playlists.total(), channels], start, read);
    let titles = items::found(jellyfin, caller, &q.paged(before[0], held(&runs, 0))).await?;
    let (titles, titles_total) = titles.into_parts();
    let totals = [titles_total, sets.total(), playlists.total(), channels];
    let (before, runs) = page(totals, start, read);
    let live = match held(&runs, 3) {
        0 => Vec::new(),
        many => channels_from(before[3], many).await.0,
    };
    let listed = |items: Vec<Item>| items.into_iter().map(Listing::work).collect();
    let mut parts = [
        titles,
        listed(sets.page(before[1], held(&runs, 1)).0),
        listed(playlists.page(before[2], held(&runs, 2)).0),
        live.into_iter().map(|channel| Listing::Live(Box::new(channel))).collect(),
    ]
    .map(Vec::into_iter);
    let mut items = Vec::new();
    for (part, many) in runs {
        items.extend(parts[part].by_ref().take(many));
    }
    let mut total = totals.iter().sum::<usize>();
    if !except.is_empty() {
        let read = items.len();
        items.retain(|item| !parse(item.hex_id()).is_some_and(|id| except.contains(&id)));
        total -= read - items.len();
        items.truncate(limit);
    }
    Ok(Some(QueryResult::new(items, total, start)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_type_has_room_and_pages_of_any_length_are_the_one_order() {
        // All a list of `totals` holds, each by its part and its place in it.
        let paged = |totals: [usize; 4], limit: usize| {
            let mut all = Vec::new();
            for start in (0..totals.iter().sum()).step_by(limit) {
                let (mut next, runs) = page(totals, start, limit);
                let places = runs.into_iter().flat_map(|(part, many)| std::iter::repeat_n(part, many));
                let before = all.len();
                all.extend(places.map(|part| {
                    next[part] += 1;
                    (part, next[part])
                }));
                assert!(all.len() - before <= limit);
            }
            all
        };
        for totals in [[0; 4], [3, 2, 1, 2], [250, 0, 0, 40], [5, 90, 0, 31], [0, 0, 25, 0], [71, 11, 11, 11]] {
            let whole = paged(totals, 1000);
            assert_eq!(whole.len(), totals.iter().sum::<usize>());
            for (part, total) in totals.into_iter().enumerate() {
                let of_part: Vec<usize> = whole.iter().filter(|(of, _)| *of == part).map(|(_, place)| *place).collect();
                assert_eq!(of_part, (1..=total).collect::<Vec<_>>(), "{totals:?}");
                let first = whole.iter().take(100).filter(|(of, _)| *of == part).count();
                assert!(first >= total.min(SHARES[part]), "{totals:?}");
            }
            for limit in [1, 3, 10, 70, 99, 100] {
                assert_eq!(paged(totals, limit), whole, "{totals:?}, {limit}");
            }
            // Asked before the titles are counted: the same ones of them.
            for start in [0, 1, 70, 80, 99, 100, 180, 300] {
                let (before, runs) = page(totals, start, 60);
                let (guessed, guess) = page([usize::MAX, totals[1], totals[2], totals[3]], start, 60);
                let of = |first: usize, many: usize| (first.min(totals[0])..(first + many).min(totals[0])).collect();
                let (is, guessed): (Vec<_>, Vec<_>) = (of(before[0], held(&runs, 0)), of(guessed[0], held(&guess, 0)));
                assert_eq!(is, guessed, "{totals:?}, {start}");
            }
        }
        assert_eq!(page([5, 0, 0, 2], usize::MAX, 100).1, [], "past the end");
    }
}
