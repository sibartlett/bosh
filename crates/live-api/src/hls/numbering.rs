//! Which segments of a playlist read again are the ones it listed before.
//!
//! A playlist that takes segments off its start says so by its first one's
//! number (RFC 8216, 6.2.2), and those that do are taken at their word. Some
//! providers send no number (so it's 0: 4.3.3.2), or always the same one.
//! The standard has a client check that a segment keeps its address under
//! its number, and stop when it doesn't (6.3.4); here the addresses then say
//! how far the playlist moved, and its segments get numbers of our own that
//! go on.

use std::hash::{DefaultHasher, Hash, Hasher};

use super::{MediaPlaylist, Segment};

/// How far a playlist is looked for to have moved between two reads, in
/// segments, and the most of them compared to tell.
const MOVED_AT_MOST: usize = 64;
const COMPARED: usize = 256;

/// How one connection tells a feed's segments apart: what its playlists said
/// so far of how it numbers them, and what the last that came held.
#[derive(Default)]
pub(super) struct Numbering {
    /// Its number moved on as its segments did: it's believed from then on.
    holds: bool,
    /// An address was listed at two reads, and none was found to be a new
    /// one of a segment that came since: they aren't made anew at every
    /// read, so when the playlist has none it had, its segments are new.
    keeps: bool,
    pub(super) contents: Contents,
    again: Option<Again>,
}

/// A playlist joined again, some of whose segments may have come before.
struct Again {
    /// The last it listed then.
    to: u64,
    /// What had come by then: not what came since, as a segment may be
    /// listed twice on purpose.
    came: Contents,
    /// The others are new for sure.
    new: bool,
}

impl Numbering {
    /// For a new connection to a feed whose last segments held `contents`.
    pub(super) fn after(contents: Contents) -> Self {
        Self { contents, ..Self::default() }
    }

    /// Numbers `now`'s segments, the first playlist a connection reads, to
    /// go on from `before`'s, the last the connection before read. False
    /// when it can't go on from segment `next`, and is to be joined again
    /// from the live edge.
    pub(super) fn resumes(&mut self, before: &MediaPlaylist, now: &mut MediaPlaylist, next: u64) -> bool {
        let believed = now.said.is_some() && !before.counted();
        let known = if believed && now.first_said() != before.first_said() { None } else { moved(before, now) };
        self.keeps = known.is_some();
        match known {
            Some(by) => now.move_from(before, by),
            None if believed => {}
            None => now.number_from(before.last_sequence().saturating_add(1)),
        }
        let resumes = (believed || known.is_some()) && now.goes_on_from(next);
        if !resumes {
            self.joins_again(now.last_sequence());
        }
        resumes
    }

    /// The playlist is joined again: some of its segments up to `to` may have
    /// come before, and are known by what they hold.
    pub(super) fn joins_again(&mut self, to: u64) {
        self.again = Some(Again { to, came: self.contents, new: false });
    }

    /// Numbers `now`'s segments to go on from `before`'s, the playlist as
    /// this connection last read it. When it was replaced by one of new
    /// segments, they're numbered after the last there was: gives back the
    /// one to go on from then.
    pub(super) fn goes_on(&mut self, before: &MediaPlaylist, now: &mut MediaPlaylist) -> Option<u64> {
        if before.segments.is_empty() || now.segments.is_empty() {
            return None;
        }
        if !before.counted() && now.first_said() != before.first_said() {
            self.holds |= now.first_said() > before.first_said();
            return None;
        }
        if self.holds {
            return None;
        }
        if let Some(by) = moved(before, now) {
            self.keeps = true;
            now.move_from(before, by);
            return None;
        }
        // One that says a number is believed until it's been wrong.
        let wrong = now.said.is_none() || before.counted();
        if wrong && self.keeps {
            now.number_from(before.last_sequence().saturating_add(1));
            let to = now.last_sequence();
            self.again = Some(Again { to, came: self.contents, new: true });
            // Its addresses may be new all the same (a token that ran out),
            // so no further back than what came is known by what it held.
            return Some(to.saturating_sub(self.contents.known().saturating_sub(1).max(2)));
        }
        let on = now.first_said().saturating_sub(before.first_said());
        now.number_from(before.first_sequence().saturating_add(on));
        None
    }

    /// Whether `segment`, read just now, came before under another number or
    /// address: it holds what one of the last then did.
    pub(super) fn came_before(&mut self, segment: &Segment, data: &[u8]) -> bool {
        let contents = Contents::of(data);
        if let Some(again) = &self.again
            && segment.sequence <= again.to
            && again.came.0.contains(&contents)
        {
            self.keeps = false;
            return true;
        }
        self.contents.add(contents);
        false
    }

    /// Whether one that came is new for sure. One listed when a playlist was
    /// joined again may have come before all the same, made anew since.
    pub(super) fn is_new(&self, segment: &Segment) -> bool {
        self.again.as_ref().is_none_or(|again| again.new || segment.sequence > again.to)
    }
}

/// How many segments `now` is past `before` (below 0: behind it), by the
/// addresses they share; `None` when they share none that tells.
fn moved(before: &MediaPlaylist, now: &MediaPlaylist) -> Option<isize> {
    /// Without its query, which may be a new token at every read.
    fn path(uri: &str) -> &str {
        uri.split(['?', '#']).next().unwrap_or(uri)
    }
    /// Its last part, as a folder may be a token too.
    fn name(uri: &str) -> &str {
        path(uri).rsplit('/').next().unwrap_or(uri)
    }
    let keys: [fn(&str) -> &str; 3] = [|uri| uri, path, name];
    keys.into_iter().enumerate().find_map(|(at, key)| {
        let keyed = |playlist: &MediaPlaylist| -> Vec<u64> {
            let compared = playlist.segments.iter().take(COMPARED + MOVED_AT_MOST);
            // Segments may be parts of one file.
            compared.map(|s| hash((key(&s.uri), s.part))).collect()
        };
        let (before, now) = (keyed(before), keyed(now));
        // A part they all have alike tells none of them apart.
        let tells = |list: &[u64]| list.iter().any(|key| *key != list[0]);
        if at > 0 && !(tells(&before) && tells(&now)) {
            return None;
        }
        // Those alike less those that aren't: an address may be listed twice
        // on purpose, so the first alike isn't enough to go by.
        let alike = |by: isize| {
            let before = before.iter().skip(by.max(0).unsigned_abs());
            let pairs = before.zip(now.iter().skip(by.min(0).unsigned_abs())).take(COMPARED);
            pairs.map(|(a, b)| if a == b { 1 } else { -1 }).sum::<i32>()
        };
        // Of two as good, the one that moved least, and on rather than back.
        let shifts = std::iter::once(0).chain((1..=MOVED_AT_MOST.cast_signed()).flat_map(|by| [by, -by]));
        let best = shifts.map(|by| (alike(by), by)).reduce(|best, next| if next.0 > best.0 { next } else { best });
        best.filter(|(alike, _)| *alike > 0).map(|(_, by)| by)
    })
}

fn hash(what: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

/// What the last few segments that came held.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Contents([u64; 8]);

impl Contents {
    /// Of a large segment, its size and its start, middle and end: the
    /// timestamps in them are its own, and reading all of it would hold the
    /// thread.
    fn of(data: &[u8]) -> u64 {
        const PART: usize = 64 << 10;
        if data.len() <= 3 * PART {
            return hash(data);
        }
        let middle = data.len() / 2;
        hash((data.len(), &data[..PART], &data[middle..middle + PART], &data[data.len() - PART..]))
    }

    /// How many are known.
    fn known(&self) -> u64 {
        self.0.iter().filter(|contents| **contents != 0).count() as u64
    }

    fn add(&mut self, contents: u64) {
        self.0.rotate_right(1);
        self.0[0] = contents;
    }
}
