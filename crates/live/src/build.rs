//! Making channels of feeds (live.md#channels-and-feeds), and everything
//! that follows from them: each channel's name, number, group, logo and
//! guide, whether it's shown, groups' order, and channels' places.
//!
//! Feeds are merged when they point to the same guide channel, and a
//! provider's variants of one channel ("BBC One HD", "BBC One 4K") always
//! are; feeds whose time-shift markers differ never are. What an
//! administrator did by hand is kept on the feeds: a feed merged or kept
//! apart stays in its channel, and gathers others that match it, but two
//! channels held by hand never become one; a feed split off stays alone.
//! A channel keeps its id across refreshes while most of its feeds stay in
//! it, so favorites and choices on it stay too.

use std::collections::{HashMap, HashSet};

use icu_collator::Collator;
use icu_collator::options::CollatorOptions;
use live_api::{GuideChannel, GuideChannelId, match_channel};
use uuid::Uuid;

use crate::names::{
    base_name, clean_channel, country_of, loose_id, match_key, number_key, tagged_key, time_shift, weighed_key,
};
use crate::{Live, LiveError};

/// The rule channels' names are cleaned by, as `live_settings.names_cleaned`
/// records it: 2 strips only a country (1, never released, stripped any two
/// or three capitals). Raised when the rule changes, so lineups are made
/// again once at start.
const NAMES_RULE: i64 = 2;

/// A feed's place in a channel, held by hand.
pub(crate) const PIN_NONE: i64 = 0;
/// Merged or kept apart: stays, and gathers feeds that match it.
pub(crate) const PIN_HELD: i64 = 1;
/// Split off: stays alone.
pub(crate) const PIN_ALONE: i64 = 2;

/// The most differently named channels one provider gives a guide id no
/// guide has before it's taken for a placeholder, not a channel's.
const ID_NAMES_AT_MOST: usize = 3;

/// A feed, as merging reads it.
#[derive(Debug, Clone)]
pub(crate) struct Feed {
    pub provider: Uuid,
    pub name: String,
    /// The guide channel it points to, compared loosely.
    pub guide_key: Option<String>,
    pub pinned: i64,
    /// Its channel before.
    pub channel: Option<Uuid>,
}

struct Sets {
    parent: Vec<usize>,
    /// The channel each set is held to by hand.
    held: Vec<Option<Uuid>>,
}

impl Sets {
    fn root(&mut self, mut at: usize) -> usize {
        while self.parent[at] != at {
            self.parent[at] = self.parent[self.parent[at]];
            at = self.parent[at];
        }
        at
    }

    /// Joins the sets of `a` and `b`, unless they're held to different
    /// channels.
    fn join(&mut self, a: usize, b: usize) {
        let (ra, rb) = (self.root(a), self.root(b));
        if ra == rb {
            return;
        }
        match (self.held[ra], self.held[rb]) {
            (Some(x), Some(y)) if x != y => {}
            (held_a, held_b) => {
                self.parent[rb] = ra;
                self.held[ra] = held_a.or(held_b);
            }
        }
    }
}

/// Each feed's channel. `feeds` come in provider order, then each
/// provider's own; `new_id` makes a channel's id.
pub(crate) fn cluster(feeds: &[Feed], new_id: &mut dyn FnMut() -> Uuid) -> Vec<Uuid> {
    let n = feeds.len();
    let mut sets = Sets { parent: (0..n).collect(), held: vec![None; n] };
    let mut by_held: HashMap<Uuid, usize> = HashMap::new();
    for (at, feed) in feeds.iter().enumerate() {
        if feed.pinned != PIN_NONE
            && let Some(channel) = feed.channel
        {
            sets.held[at] = Some(channel);
            match by_held.get(&channel) {
                Some(&first) => sets.join(first, at),
                None => {
                    by_held.insert(channel, at);
                }
            }
        }
    }
    // A provider's variants of a name merge only when they don't point to
    // different guide channels ("Eurosport 1" in UK and in DE); ids that
    // differ only by quality ("SkySportsF1HD.uk") are one channel's.
    let variant = |feed: &Feed| {
        let base = base_name(&feed.name);
        (!base.is_empty()).then(|| ('v', feed.provider.to_string(), base, time_shift(&feed.name)))
    };
    let mut guides_of: HashMap<(char, String, String, Option<String>), HashSet<String>> = HashMap::new();
    for feed in feeds {
        if let Some(key) = variant(feed) {
            let guides = guides_of.entry(key).or_default();
            if let Some(guide) = &feed.guide_key {
                guides.insert(without_quality(guide));
            }
        }
    }
    let mut first_of: HashMap<(char, String, String, Option<String>), usize> = HashMap::new();
    for (at, feed) in feeds.iter().enumerate() {
        if feed.pinned == PIN_ALONE && feed.channel.is_some() {
            continue;
        }
        let marker = time_shift(&feed.name);
        let mut keys = Vec::with_capacity(2);
        if let Some(guide) = &feed.guide_key {
            keys.push(('g', String::new(), guide.clone(), marker));
        }
        if let Some(key) = variant(feed)
            && guides_of.get(&key).is_none_or(|g| g.len() <= 1)
        {
            keys.push(key);
        }
        for key in keys {
            match first_of.get(&key) {
                Some(&first) => sets.join(first, at),
                None => {
                    first_of.insert(key, at);
                }
            }
        }
    }
    // Each set's channel: the one it's held to, else the one most of its
    // feeds were in that no bigger set took, else a new one.
    let mut members: HashMap<usize, Vec<usize>> = HashMap::new();
    for at in 0..n {
        let root = sets.root(at);
        members.entry(root).or_default().push(at);
    }
    let mut roots: Vec<usize> = members.keys().copied().collect();
    roots.sort_by_key(|r| (std::cmp::Reverse(members[r].len()), members[r][0]));
    let mut taken: HashSet<Uuid> = by_held.keys().copied().collect();
    let mut channel_of = vec![Uuid::nil(); n];
    for root in roots {
        let feeds_in = &members[&root];
        let channel = match sets.held[root] {
            Some(held) => held,
            None => {
                let mut votes: HashMap<Uuid, usize> = HashMap::new();
                for &at in feeds_in {
                    if let Some(before) = feeds[at].channel.filter(|c| !taken.contains(c)) {
                        *votes.entry(before).or_default() += 1;
                    }
                }
                let best =
                    votes.into_iter().max_by_key(|(id, count)| (*count, std::cmp::Reverse(*id))).map(|(id, _)| id);
                let channel = best.unwrap_or_else(&mut *new_id);
                taken.insert(channel);
                channel
            }
        };
        for &at in feeds_in {
            channel_of[at] = channel;
        }
    }
    channel_of
}

/// What a tuner's channel merges by: its number and its name (a call
/// sign) both, so two tuners in one market share their channels, and two
/// markets' channels on one number stay apart. Never a guide's loose id:
/// it has a space.
fn tuner_key(number: Option<&str>, name: &str) -> String {
    format!("tuner {} {}", number.map(loose_id).unwrap_or_default(), match_key(name))
}

/// Puts `channel` under `key`, or none there once two channels have it.
fn only_one(names: &mut HashMap<String, Option<String>>, key: String, channel: &str) {
    names
        .entry(key)
        .and_modify(|c| {
            if c.as_deref() != Some(channel) {
                *c = None;
            }
        })
        .or_insert_with(|| Some(channel.to_owned()));
}

/// A loose guide id without the qualities providers mark variants with,
/// for comparing a provider's variants only.
fn without_quality(id: &str) -> String {
    ["uhd", "fhd", "hd", "4k", "sd"].iter().fold(id.to_owned(), |id, mark| id.replace(mark, ""))
}

/// A tuner's channel, as a guide's stations are matched to it.
pub(crate) struct Tuned<'a> {
    pub provider: Uuid,
    pub number: Option<&'a str>,
    pub name: &'a str,
}

/// The guides, in the order channels take them, and what's in them.
pub(crate) struct GuideIndex {
    /// Guides in order.
    pub order: Vec<Uuid>,
    /// Each guide's channels by loose id.
    by_id: HashMap<Uuid, HashMap<String, String>>,
    /// Each guide's channels by name.
    names: HashMap<Uuid, GuideNames>,
    /// The guide channels with programs.
    with_programs: HashSet<(Uuid, String)>,
    /// Each guide's channels with a call sign or numbers, for matching a
    /// tuner's channels ([`match_channel`]).
    stations: HashMap<Uuid, Vec<GuideChannel>>,
}

/// A guide's channels by name, as Pley finds them: a name as the guide
/// writes it (case aside), then with its bracketed words (`BBC One
/// (Scotland)` finds `BBC One Scotland`), of those with programs; then by
/// [`match_key`], one with programs first; then by another name, when one
/// channel has it.
#[derive(Debug, Default)]
pub(crate) struct GuideNames {
    as_written: HashMap<String, String>,
    tagged: HashMap<String, String>,
    /// Channels named alike only once their brackets are left out (`ITV
    /// (London)`, `ITV (Granada)`) are a guess, and their name finds none,
    /// unless one is named without them (`BBC One HD` beside `BBC One
    /// (Scotland)`). A provider's streams of one channel (`[Backup]`,
    /// `[Multi Audio]`, a quality) are that channel.
    /// With the name it was found by, weighed ([`weighed_key`]).
    by_name: HashMap<String, (String, String)>,
    by_other_name: HashMap<String, Option<String>>,
}

/// A guide's channel as [`GuideNames`] are made of it.
pub(crate) struct NamedChannel {
    pub id: String,
    pub name: String,
    /// Its other names, as [`match_key`]s.
    pub other_keys: Vec<String>,
    pub with_programs: bool,
}

impl GuideNames {
    /// Of a guide's channels, in the order it lists them.
    pub fn new(channels: &[NamedChannel]) -> Self {
        let mut names = Self::default();
        // The channels of each name, those with programs first, with their
        // names weighed.
        let mut named: HashMap<String, Vec<(&str, bool, String)>> = HashMap::new();
        let (with, without): (Vec<_>, Vec<_>) = channels.iter().partition(|c| c.with_programs);
        for c in with.into_iter().chain(without) {
            for other in &c.other_keys {
                only_one(&mut names.by_other_name, other.clone(), &c.id);
            }
            let key = match_key(&c.name);
            if key.is_empty() {
                // A name of nothing (`###`) finds no channel.
                continue;
            }
            let found = named.entry(key).or_default();
            // Those without programs only where none has them.
            if found.first().is_none_or(|(_, with, _)| *with == c.with_programs) {
                found.push((c.id.as_str(), c.with_programs, weighed_key(&c.name)));
            }
            if c.with_programs {
                names.as_written.entry(c.name.trim().to_lowercase()).or_insert_with(|| c.id.clone());
                let tagged = tagged_key(&c.name);
                if !tagged.is_empty() {
                    names.tagged.entry(tagged).or_insert_with(|| c.id.clone());
                }
            }
        }
        names.by_name = named
            .into_iter()
            .filter_map(|(key, found)| {
                let (first, _, weighed) = found.first()?;
                let one = found.iter().all(|(id, _, w)| id == first || w == weighed);
                let (channel, weighed) = if one {
                    (*first, weighed.clone())
                } else {
                    found.iter().find(|(_, _, w)| *w == key).map(|(id, _, w)| (*id, w.clone()))?
                };
                Some((key, (channel.to_owned(), weighed)))
            })
            .collect();
        names
    }

    /// The channel of the name `keys` are of. `strictly`, one found by its
    /// [`match_key`] only where the names weigh alike (a quality or a
    /// provider's stream aside): what feeds are merged by, so `ITV
    /// (Granada)` isn't merged with the guide's `ITV (London)`, though it
    /// may take its programs.
    fn find(&self, keys: &NameKeys, strictly: bool) -> Option<String> {
        if keys.key.is_empty() {
            return None;
        }
        if let Some(channel) = self.as_written.get(&keys.written).or_else(|| self.tagged.get(&keys.tagged)) {
            return Some(channel.clone());
        }
        match self.by_name.get(&keys.key) {
            Some((channel, weighed)) if !strictly || *weighed == keys.weighed => Some(channel.clone()),
            // Named alike only without the brackets that tell them apart:
            // not the same channel, under another name either.
            Some(_) if strictly => None,
            _ => self.by_other_name.get(&keys.key)?.clone(),
        }
    }
}

/// A name as [`GuideNames`] finds it, worked out once for every guide
/// looked in: as written (case aside), with its bracketed words, its
/// [`match_key`], and weighed.
pub(crate) struct NameKeys {
    written: String,
    tagged: String,
    key: String,
    weighed: String,
}

impl NameKeys {
    pub fn of(name: &str) -> Self {
        Self {
            written: name.trim().to_lowercase(),
            tagged: tagged_key(name),
            key: match_key(name),
            weighed: weighed_key(name),
        }
    }
}

impl GuideIndex {
    pub async fn load(live: &Live) -> Result<Self, LiveError> {
        let db = live.0.db.read();
        // A provider's own guide (and the one its playlist names) by the
        // providers' order, then the others.
        let order: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT g.connection_id AS "id: Uuid" FROM live_guides g
               LEFT JOIN live_providers p ON p.connection_id = g.connection_id OR p.header_guide = g.connection_id
               ORDER BY p.position IS NULL, p.position, g.position"#
        )
        .fetch_all(db)
        .await?;
        let mut order_unique = Vec::with_capacity(order.len());
        for id in order {
            if !order_unique.contains(&id) {
                order_unique.push(id);
            }
        }
        // In the order each guide lists them.
        let rows = sqlx::query!(
            r#"SELECT guide AS "guide: Uuid", channel, name, call_sign, numbers, other_keys
               FROM live_guide_channels ORDER BY rowid"#
        )
        .fetch_all(db)
        .await?;
        let with_programs: HashSet<(Uuid, String)> =
            sqlx::query!(r#"SELECT DISTINCT guide AS "guide: Uuid", channel FROM live_programs"#)
                .fetch_all(db)
                .await?
                .into_iter()
                .map(|r| (r.guide, r.channel))
                .collect();
        let mut by_id: HashMap<Uuid, HashMap<String, String>> = HashMap::new();
        let mut stations: HashMap<Uuid, Vec<GuideChannel>> = HashMap::new();
        let mut named: HashMap<Uuid, Vec<NamedChannel>> = HashMap::new();
        for row in rows {
            let numbers: Vec<String> = serde_json::from_str(&row.numbers).unwrap_or_default();
            if row.call_sign.is_some() || !numbers.is_empty() {
                stations.entry(row.guide).or_default().push(GuideChannel {
                    id: GuideChannelId(row.channel.clone()),
                    name: row.name.clone(),
                    other_names: Vec::new(),
                    call_sign: row.call_sign,
                    numbers,
                    affiliate: None,
                    logo: None,
                });
            }
            by_id.entry(row.guide).or_default().insert(loose_id(&row.channel), row.channel.clone());
            let with_programs = with_programs.contains(&(row.guide, row.channel.clone()));
            named.entry(row.guide).or_default().push(NamedChannel {
                id: row.channel,
                name: row.name,
                other_keys: serde_json::from_str(&row.other_keys).unwrap_or_default(),
                with_programs,
            });
        }
        let names = named.into_iter().map(|(guide, channels)| (guide, GuideNames::new(&channels))).collect();
        Ok(Self { order: order_unique, by_id, names, with_programs, stations })
    }

    /// Whether a guide has a channel of loose id `id`.
    pub fn knows(&self, id: &str) -> bool {
        self.by_id.values().any(|channels| channels.contains_key(id))
    }

    /// The guide channel a feed named `name` with `guide_id` points to,
    /// compared loosely: its id where it has one it can be trusted with,
    /// else its name, in the first guide that has it.
    pub fn key_of(&self, guide_id: Option<&str>, name: &str, trusted: &dyn Fn(&str) -> bool) -> Option<String> {
        if let Some(id) = guide_id.map(loose_id).filter(|id| !id.is_empty() && trusted(id)) {
            return Some(id);
        }
        // What feeds merge by: a channel found by name only as strictly
        // as [`GuideNames::find`] says.
        let keys = NameKeys::of(name);
        self.order.iter().find_map(|guide| self.named(guide, &keys, true).map(|c| loose_id(&c)))
    }

    /// The channel of `guide` of the name `keys` are of.
    fn named(&self, guide: &Uuid, keys: &NameKeys, strictly: bool) -> Option<String> {
        self.names.get(guide)?.find(keys, strictly)
    }

    /// The first guide, in order, with programs for a channel whose feeds
    /// point to `keys` or are named `names` (each with its feed's
    /// provider), or whose tuners' channels (`tuned`) are its stations; and
    /// that guide's channel. A tuner's own guide (one of `tuners`) is
    /// matched only to its own feeds: another market's tuner has the same
    /// numbers and names.
    pub fn choose(
        &self,
        keys: &[(Uuid, String)],
        names: &[(Uuid, String)],
        tuned: &[Tuned<'_>],
        tuners: &HashSet<Uuid>,
    ) -> Option<(Uuid, String)> {
        let names: Vec<(Uuid, NameKeys)> = names.iter().map(|(p, n)| (*p, NameKeys::of(n))).collect();
        for guide in &self.order {
            let fits = |provider: &Uuid| !tuners.contains(guide) || provider == guide;
            // A tuner's guide id is its number, another market's too: it
            // matches by id only in the tuner's own guide.
            let fits_id = |provider: &Uuid| fits(provider) && (!tuners.contains(provider) || provider == guide);
            let found = keys
                .iter()
                .filter(|(p, _)| fits_id(p))
                .find_map(|(_, k)| self.by_id.get(guide)?.get(k).cloned())
                .or_else(|| names.iter().filter(|(p, _)| fits(p)).find_map(|(_, n)| self.named(guide, n, false)))
                .or_else(|| {
                    let stations = self.stations.get(guide)?;
                    tuned
                        .iter()
                        .filter(|t| fits(&t.provider))
                        .find_map(|t| Some(match_channel(stations, t.number, t.name)?.0.id.0.clone()))
                });
            if let Some(channel) = found
                && self.with_programs.contains(&(*guide, channel.clone()))
            {
                return Some((*guide, channel));
            }
        }
        None
    }
}

impl Live {
    /// Makes the channels again once if they were made by an earlier rule
    /// for cleaning channels' names (or before any), so a lineup shows them
    /// by this one without waiting for its next refresh.
    pub async fn clean_names_once(&self) -> Result<(), LiveError> {
        let cleaned = sqlx::query_scalar!("SELECT names_cleaned FROM live_settings WHERE id = 1")
            .fetch_optional(self.0.db.read())
            .await?;
        if cleaned.is_none_or(|c| c >= NAMES_RULE) {
            return Ok(());
        }
        self.rebuild().await?;
        let mut tx = self.0.db.write().await?;
        sqlx::query!("UPDATE live_settings SET names_cleaned = ?1 WHERE id = 1", NAMES_RULE).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Makes channels of the feeds again, and everything that follows.
    pub async fn rebuild(&self) -> Result<(), LiveError> {
        let _one = self.0.building.lock().await;
        let index = GuideIndex::load(self).await?;
        let db = self.0.db.read();
        // The tuners, feeds read or not: one's own guide is no guide for
        // another's channels.
        let tuners: HashSet<Uuid> =
            sqlx::query_scalar!(r#"SELECT connection_id AS "id: Uuid" FROM live_providers WHERE tuner = 1"#)
                .fetch_all(db)
                .await?
                .into_iter()
                .collect();
        let rows = sqlx::query!(
            r#"SELECT f.provider AS "provider: Uuid", f.feed_id, f.name, f.number, f.source_group, f.logo,
                      f.guide_id, f.quality, f.pinned, f.channel_id AS "channel: Uuid", f.missing_since,
                      f.offline_since, f.unplayable_since, p.choosing, p.subscription, p.tuner,
                      COALESCE(s.left_out, 0) AS "left_out!: i64"
               FROM live_feeds f JOIN live_providers p ON p.connection_id = f.provider
               LEFT JOIN live_group_sources s ON s.provider = f.provider AND s.source_name = f.source_group
               WHERE f.divider = 0
               ORDER BY p.position, f.position"#
        )
        .fetch_all(db)
        .await?;
        let (present, missing): (Vec<_>, Vec<_>) = rows.into_iter().partition(|r| r.missing_since.is_none());
        // An id no guide has merges feeds only while no provider gives it to
        // many differently named channels: a placeholder ("(no tvg-id)") on
        // hundreds of them merges none.
        let mut names_of: HashMap<(Uuid, String), HashSet<String>> = HashMap::new();
        for r in &present {
            if let Some(id) = r.guide_id.as_deref().map(loose_id).filter(|id| !id.is_empty()) {
                names_of.entry((r.provider, id)).or_default().insert(match_key(&base_name(&r.name)));
            }
        }
        // One provider giving it to many is enough: it merges no one's.
        let placeholders: HashSet<String> =
            names_of.into_iter().filter(|(_, names)| names.len() > ID_NAMES_AT_MOST).map(|((_, id), _)| id).collect();
        let feeds: Vec<Feed> = present
            .iter()
            .map(|r| Feed {
                provider: r.provider,
                name: r.name.clone(),
                guide_key: if r.tuner != 0 {
                    Some(tuner_key(r.number.as_deref().or(r.guide_id.as_deref()), &r.name))
                } else {
                    index.key_of(r.guide_id.as_deref(), &r.name, &|id: &str| {
                        index.knows(id) || !placeholders.contains(id)
                    })
                },
                pinned: r.pinned,
                channel: r.channel,
            })
            .collect();
        let context = self.0.context.clone();
        let channel_of = cluster(&feeds, &mut || context.new_id());

        let sources: HashMap<(Uuid, String), Uuid> = sqlx::query!(
            r#"SELECT provider AS "provider: Uuid", source_name, group_id AS "group_id: Uuid" FROM live_group_sources"#
        )
        .fetch_all(db)
        .await?
        .into_iter()
        .map(|r| ((r.provider, r.source_name), r.group_id))
        .collect();

        // Each channel's feeds, present ones in order.
        let mut of_channel: HashMap<Uuid, Vec<usize>> = HashMap::new();
        for (at, channel) in channel_of.iter().enumerate() {
            of_channel.entry(*channel).or_default().push(at);
        }
        let kept_by_missing: HashSet<Uuid> = missing.iter().filter_map(|r| r.channel).collect();

        let existing = sqlx::query!(
            r#"SELECT id AS "id: Uuid", set_name, set_number, set_group AS "set_group: Uuid", hidden,
                      set_guide AS "set_guide: Uuid", set_guide_channel, logo_url
               FROM live_channels"#
        )
        .fetch_all(db)
        .await?;
        let existing: HashMap<Uuid, _> = existing.into_iter().map(|r| (r.id, r)).collect();

        let groups = load_groups(self).await?;
        let group_rank: HashMap<Uuid, i64> = groups.iter().map(|g| (g.id, g.rank)).collect();
        let group_hidden: HashMap<Uuid, bool> = groups.iter().map(|g| (g.id, g.hidden)).collect();

        struct Made {
            id: Uuid,
            /// As people see it: cleaned of its region, or as renamed.
            name: String,
            /// The region cleaned off its name; none when renamed.
            region: Option<String>,
            /// What it's found by: the provider's own name, or as renamed.
            search_name: String,
            number: Option<String>,
            group: Option<Uuid>,
            logo: Option<(Uuid, String)>,
            quality: Option<String>,
            guide: Option<(Uuid, String)>,
            shown: bool,
            offline: bool,
        }
        let mut made: Vec<Made> = Vec::new();
        let mut ids: Vec<Uuid> = of_channel.keys().copied().collect();
        ids.extend(kept_by_missing.iter().filter(|c| !of_channel.contains_key(c)));
        for id in ids {
            let members: Vec<&_> = match of_channel.get(&id) {
                Some(members) => members.iter().map(|&at| &present[at]).collect(),
                None => missing.iter().filter(|r| r.channel == Some(id)).collect(),
            };
            let before = existing.get(&id);
            // The feeds that count: of providers chosen from, and not in a
            // group their large provider left out of its choice while the
            // channel is in it (once moved to another group by hand, they
            // count again). With none, every feed is read, and none shows.
            let moved = before.is_some_and(|b| b.set_group.is_some());
            let taken: Vec<&_> =
                members.iter().copied().filter(|m| m.choosing == 0 && (m.left_out == 0 || moved)).collect();
            let any_taken = !taken.is_empty();
            let counted = if any_taken { taken } else { members.clone() };
            let Some(first) = counted.first() else { continue };
            let set_group = before.and_then(|b| b.set_group);
            let group = set_group.or_else(|| sources.get(&(first.provider, first.source_group.clone())).copied());
            let number = before.and_then(|b| b.set_number.clone()).or_else(|| first.number.clone());
            // An administrator's name is kept as it is; the provider's is
            // cleaned of its region, when that's a country.
            let (name, region, search_name) = match before.and_then(|b| b.set_name.clone()) {
                Some(set) => (set.clone(), None, set.to_lowercase()),
                None => {
                    let (name, region) = clean_channel(&first.name);
                    let name = if name.is_empty() { first.name.clone() } else { name };
                    (name, region, first.name.to_lowercase())
                }
            };
            let logo = counted.iter().find_map(|m| m.logo.clone().map(|l| (m.provider, l)));
            let quality = counted.iter().filter_map(|m| m.quality.as_deref()).max_by_key(|q| quality_rank(q));
            let keys: Vec<(Uuid, String)> = counted
                .iter()
                .filter_map(|m| Some((m.provider, m.guide_id.as_deref().map(loose_id)?)))
                .filter(|(_, k)| !k.is_empty())
                .collect();
            let names: Vec<(Uuid, String)> = counted.iter().map(|m| (m.provider, m.name.clone())).collect();
            let tuned: Vec<Tuned<'_>> = counted
                .iter()
                .filter(|m| m.tuner != 0)
                .map(|m| Tuned { provider: m.provider, number: m.number.as_deref(), name: m.name.as_str() })
                .collect();
            let guide = match before.and_then(|b| b.set_guide.zip(b.set_guide_channel.clone())) {
                Some(set) => Some(set),
                None => index.choose(&keys, &names, &tuned, &tuners),
            };
            let live_feed = any_taken && counted.iter().any(|m| m.missing_since.is_none());
            // A lapsed account's feeds are offline until it's renewed.
            let offline = counted.iter().all(|m| {
                m.missing_since.is_some()
                    || m.offline_since.is_some()
                    || m.unplayable_since.is_some()
                    || matches!(m.subscription.as_deref(), Some("expired" | "disabled"))
            });
            let hidden = before.is_some_and(|b| b.hidden != 0);
            let group_shown = group.is_none_or(|g| !group_hidden.get(&g).copied().unwrap_or(false));
            made.push(Made {
                id,
                name,
                region,
                search_name,
                number,
                group,
                logo,
                quality: quality.map(str::to_owned),
                guide,
                shown: live_feed && !hidden && group_shown,
                offline,
            });
        }
        made.sort_by(|a, b| {
            let rank = |m: &Made| m.group.and_then(|g| group_rank.get(&g).copied()).unwrap_or(i64::MAX);
            let number = |m: &Made| number_key(m.number.as_deref()).unwrap_or(i64::MAX);
            (rank(a), number(a), a.name.to_lowercase(), a.id).cmp(&(rank(b), number(b), b.name.to_lowercase(), b.id))
        });

        let twins = twins(made.iter().filter(|m| m.shown).map(|m| (m.name.as_str(), m.region.as_deref())));

        let now = self.now();
        let mut tx = self.0.db.write().await?;
        for (rank, m) in made.iter().enumerate() {
            let rank = i64::try_from(rank).unwrap_or(i64::MAX);
            let number_key = number_key(m.number.as_deref());
            let (logo_provider, logo_url) = m.logo.clone().unzip();
            let (guide, guide_channel) = m.guide.clone().unzip();
            let shown = i64::from(m.shown);
            let offline = i64::from(m.offline);
            let twin = m.shown && m.region.is_some() && twins.contains(&m.name.to_lowercase());
            if !existing.contains_key(&m.id) {
                sqlx::query!("INSERT INTO live_channels (id, name, created) VALUES (?1, ?2, ?3)", m.id, m.name, now)
                    .execute(&mut *tx)
                    .await?;
            }
            let logo_changed = existing.get(&m.id).is_none_or(|b| b.logo_url != logo_url);
            sqlx::query!(
                "UPDATE live_channels SET name = ?2, number = ?3, number_key = ?4, group_id = ?5,
                     logo_provider = ?6, logo_url = ?7, logo_hash = CASE WHEN ?8 THEN NULL ELSE logo_hash END,
                     logo_plate = CASE WHEN ?8 THEN NULL ELSE logo_plate END,
                     quality = ?9, guide = ?10, guide_channel = ?11, shown = ?12, offline = ?13, rank = ?14,
                     search_name = ?15, region = ?16, twin = ?17
                 WHERE id = ?1",
                m.id,
                m.name,
                m.number,
                number_key,
                m.group,
                logo_provider,
                logo_url,
                logo_changed,
                m.quality,
                guide,
                guide_channel,
                shown,
                offline,
                rank,
                m.search_name,
                m.region,
                twin
            )
            .execute(&mut *tx)
            .await?;
        }
        for (at, row) in present.iter().enumerate() {
            let channel = channel_of[at];
            if row.channel != Some(channel) {
                sqlx::query!(
                    "UPDATE live_feeds SET channel_id = ?3 WHERE provider = ?1 AND feed_id = ?2",
                    row.provider,
                    row.feed_id,
                    channel
                )
                .execute(&mut *tx)
                .await?;
            }
        }
        // Channels no feed is in any more go, and favorites on them.
        sqlx::query!(
            "DELETE FROM live_channels WHERE id NOT IN (SELECT channel_id FROM live_feeds WHERE channel_id IS NOT NULL)"
        )
        .execute(&mut *tx)
        .await?;
        for group in &groups {
            sqlx::query!("UPDATE live_groups SET rank = ?2 WHERE id = ?1", group.id, group.rank)
                .execute(&mut *tx)
                .await?;
        }
        sqlx::query!(
            "UPDATE live_groups SET channels =
                 (SELECT COUNT(*) FROM live_channels c WHERE c.group_id = live_groups.id AND c.shown = 1)"
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        self.0.shown.forget();
        self.0.on_air.forget();
        Ok(())
    }
}

/// The names, lower case, that shown channels from more than one region
/// share ("BBC 1 HD" from UK and from CA, or from UK and with none): those
/// channels are shown with their region beside them.
fn twins<'a>(shown: impl Iterator<Item = (&'a str, Option<&'a str>)>) -> HashSet<String> {
    // One country is one region however it's written: UK and GB, CAN and CA.
    let mut regions: HashMap<String, HashSet<Option<String>>> = HashMap::new();
    for (name, region) in shown {
        let region = region.map(|r| country_of(r).map_or_else(|| r.to_ascii_uppercase(), str::to_owned));
        regions.entry(name.to_lowercase()).or_default().insert(region);
    }
    regions.into_iter().filter(|(_, regions)| regions.len() > 1).map(|(name, _)| name).collect()
}

fn quality_rank(quality: &str) -> u8 {
    match quality {
        "uhd" => 4,
        "fhd" => 3,
        "hd" => 2,
        _ => 1,
    }
}

/// A group, with its place in Group order (live.md#group-order).
pub(crate) struct RankedGroup {
    pub id: Uuid,
    pub hidden: bool,
    pub rank: i64,
}

/// Compares names by the rules of `language` (a BCP 47 tag: accents beside
/// their letters, Chinese by its own order), else by Unicode's own.
pub(crate) fn name_order(language: Option<&str>) -> impl Fn(&str, &str) -> std::cmp::Ordering {
    let locale: Option<icu_locale_core::Locale> = language.and_then(|l| l.parse().ok());
    let collator = locale
        .and_then(|l| Collator::try_new((&l).into(), CollatorOptions::default()).ok())
        .or_else(|| Collator::try_new(Default::default(), CollatorOptions::default()).ok());
    move |a: &str, b: &str| match &collator {
        Some(collator) => collator.compare(a, b),
        None => a.to_lowercase().cmp(&b.to_lowercase()),
    }
}

/// The groups in Group order: the administrators' first, then as the
/// providers list them, by the providers' order, a provider with Sort A to
/// Z having its groups by name in the places they take, by the rules of
/// the server's language.
pub(crate) async fn load_groups(live: &Live) -> Result<Vec<RankedGroup>, LiveError> {
    let language = match live.0.catalog.get() {
        Some(catalog) => match catalog.defaults().await {
            Ok(defaults) => Some(defaults.language),
            Err(err) => {
                tracing::warn!("the server's language can't be read; groups go by Unicode's order: {err}");
                None
            }
        },
        None => None,
    };
    let order = name_order(language.as_deref());
    let db = live.0.db.read();
    let groups =
        sqlx::query!(r#"SELECT id AS "id: Uuid", name, hidden, admin_position FROM live_groups"#).fetch_all(db).await?;
    let sources = sqlx::query!(
        r#"SELECT s.group_id AS "group: Uuid", s.provider AS "provider: Uuid", p.sort_groups FROM live_group_sources s
           JOIN live_providers p ON p.connection_id = s.provider
           ORDER BY p.position, s.position"#
    )
    .fetch_all(db)
    .await?;
    let name_of: HashMap<Uuid, &str> = groups.iter().map(|g| (g.id, g.name.as_str())).collect();
    let by_name = |a: &Uuid, b: &Uuid| {
        order(name_of.get(a).copied().unwrap_or_default(), name_of.get(b).copied().unwrap_or_default()).then(a.cmp(b))
    };
    let mut ordered: Vec<Uuid> = Vec::with_capacity(groups.len());
    let mut by_admin: Vec<(i64, Uuid)> = groups.iter().filter_map(|g| g.admin_position.map(|p| (p, g.id))).collect();
    by_admin.sort();
    ordered.extend(by_admin.iter().map(|(_, id)| *id));
    let mut seen: HashSet<Uuid> = ordered.iter().copied().collect();
    // Runs of groups first listed by one provider; a sorting provider's
    // run is sorted by name.
    let mut run: Vec<Uuid> = Vec::new();
    let mut run_sorted = false;
    let mut run_provider: Option<Uuid> = None;
    let flush = |run: &mut Vec<Uuid>, sorted: bool, ordered: &mut Vec<Uuid>| {
        if sorted {
            run.sort_by(by_name);
        }
        ordered.append(run);
    };
    for source in sources {
        if !seen.insert(source.group) {
            continue;
        }
        let sorted = source.sort_groups != 0;
        if sorted != run_sorted || run_provider != Some(source.provider) {
            flush(&mut run, run_sorted, &mut ordered);
            run_sorted = sorted;
            run_provider = Some(source.provider);
        }
        run.push(source.group);
    }
    flush(&mut run, run_sorted, &mut ordered);
    let mut rest: Vec<Uuid> =
        groups.iter().filter(|g| !seen.contains(&g.id) && !ordered.contains(&g.id)).map(|g| g.id).collect();
    rest.sort_by(by_name);
    ordered.extend(rest);
    let hidden: HashMap<Uuid, bool> = groups.iter().map(|g| (g.id, g.hidden != 0)).collect();
    Ok(ordered
        .into_iter()
        .enumerate()
        .map(|(rank, id)| RankedGroup {
            id,
            hidden: hidden.get(&id).copied().unwrap_or(false),
            rank: i64::try_from(rank).unwrap_or(i64::MAX),
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn feed(provider: u128, name: &str, guide: Option<&str>) -> Feed {
        Feed {
            provider: Uuid::from_u128(provider),
            name: name.into(),
            guide_key: guide.map(loose_id),
            pinned: PIN_NONE,
            channel: None,
        }
    }

    fn ids() -> impl FnMut() -> Uuid {
        let mut next = 1000u128;
        move || {
            next += 1;
            Uuid::from_u128(next)
        }
    }

    #[test]
    fn shared_ids_merge_across_providers_but_markers_stay_apart() {
        let feeds = [
            feed(1, "BBC One East", Some("bbc1.uk")),
            feed(1, "BBC One West", Some("bbc1.uk")),
            feed(2, "BBC One East HD", Some("BBC1.uk")),
            feed(1, "ITV", Some("itv.uk")),
            feed(1, "ITV +1", Some("itv.uk")),
        ];
        let c = cluster(&feeds, &mut ids());
        assert_eq!(c[0], c[2], "East from both providers");
        assert_ne!(c[0], c[1], "East and West");
        assert_ne!(c[3], c[4], "a channel and its +1");
    }

    #[test]
    fn variants_merge_within_a_provider() {
        let feeds = [feed(1, "BBC Two HD", None), feed(1, "BBC Two 4K", None), feed(2, "BBC Two HD", None)];
        let c = cluster(&feeds, &mut ids());
        assert_eq!(c[0], c[1], "a provider's variants");
        assert_ne!(c[0], c[2], "without a guide channel, another provider's stays its own");
    }

    #[test]
    fn variants_with_different_guides_stay_apart() {
        let feeds = [
            feed(1, "Eurosport 1", Some("Eurosport1.uk")),
            feed(1, "Eurosport 1", Some("Eurosport1.de")),
            feed(1, "Eurosport 1 HD", None),
        ];
        let c = cluster(&feeds, &mut ids());
        assert_ne!(c[0], c[1], "a channel in two countries");

        let feeds = [
            feed(1, "Sky Sports F1", Some("SkySportsF1.uk")),
            feed(1, "Sky Sports F1 HD", Some("SkySportsF1HD.uk")),
            feed(1, "Sky Sports F1 FHD", None),
        ];
        let c = cluster(&feeds, &mut ids());
        assert_eq!((c[0], c[0]), (c[1], c[2]), "ids that differ by quality are one channel's");
    }

    #[test]
    fn choices_by_hand_survive() {
        let held = Uuid::from_u128(7);
        let other = Uuid::from_u128(8);
        let mut feeds = vec![
            feed(1, "Sky Sports", Some("sky.uk")),
            feed(2, "Sky Sport Main", Some("skymain.uk")),
            feed(1, "Sky News HD", Some("news.uk")),
            feed(1, "Sky News 4K", Some("news.uk")),
        ];
        // Merged by hand: both held to one channel, though their ids differ.
        feeds[0].pinned = PIN_HELD;
        feeds[0].channel = Some(held);
        feeds[1].pinned = PIN_HELD;
        feeds[1].channel = Some(held);
        // Split off by hand: stays alone, though a variant.
        feeds[3].pinned = PIN_ALONE;
        feeds[3].channel = Some(other);
        let c = cluster(&feeds, &mut ids());
        assert_eq!((c[0], c[1]), (held, held));
        assert_eq!(c[3], other);
        assert_ne!(c[2], other);

        // A new feed with the held channel's id joins it.
        feeds.push(feed(3, "Sky Sports UK", Some("sky.uk")));
        let c = cluster(&feeds, &mut ids());
        assert_eq!(c[4], held);

        // Kept apart: two held channels never merge, though their ids match.
        let mut apart = vec![feed(1, "BBC One", Some("bbc1")), feed(2, "BBC One", Some("bbc1"))];
        apart[0].pinned = PIN_HELD;
        apart[0].channel = Some(held);
        apart[1].pinned = PIN_HELD;
        apart[1].channel = Some(other);
        let c = cluster(&apart, &mut ids());
        assert_eq!((c[0], c[1]), (held, other));
    }

    #[test]
    fn a_tuners_channel_takes_its_station() {
        let guide = Uuid::from_u128(9);
        let station = |id: &str, call_sign: &str, number: &str| GuideChannel {
            id: GuideChannelId(id.into()),
            name: call_sign.into(),
            other_names: Vec::new(),
            call_sign: Some(call_sign.into()),
            numbers: vec![number.into()],
            affiliate: None,
            logo: None,
        };
        let index = GuideIndex {
            order: vec![guide],
            by_id: [(guide, [("19651".to_owned(), "19651".to_owned())].into_iter().collect())].into_iter().collect(),
            names: HashMap::new(),
            with_programs: [(guide, "19651".to_owned()), (guide, "11299".to_owned())].into_iter().collect(),
            stations: [(guide, vec![station("19651", "WLSDT", "7.1"), station("11299", "WTTWDT", "11.1")])]
                .into_iter()
                .collect(),
        };
        let none = HashSet::new();
        let tuned = |provider: Uuid, number: Option<&'static str>, name: &'static str| Tuned { provider, number, name };
        let other = Uuid::from_u128(10);
        let by_number = [tuned(other, Some("7.1"), "ABC")];
        assert_eq!(index.choose(&[], &[], &by_number, &none), Some((guide, "19651".to_owned())), "by number");
        let by_call_sign = [tuned(other, None, "WTTW-HD")];
        assert_eq!(index.choose(&[], &[], &by_call_sign, &none), Some((guide, "11299".to_owned())), "by call sign");
        assert_eq!(
            index.choose(&[], &[(other, "WLS".to_owned())], &[], &none),
            None,
            "not a tuner's: never by station"
        );

        // The guide is a tuner's own: another market's tuner, with the same
        // number, never takes it; its own channels do.
        let tuners: HashSet<Uuid> = [guide, other].into_iter().collect();
        let kabc = [tuned(other, Some("7.1"), "KABC-DT")];
        assert_eq!(index.choose(&[], &[], &kabc, &tuners), None, "another market's 7.1");
        let wls = [tuned(guide, Some("7.1"), "WLS-DT")];
        assert_eq!(index.choose(&[], &[], &wls, &tuners), Some((guide, "19651".to_owned())), "its own");
        let by_id = [(other, "19651".to_owned())];
        assert_eq!(index.choose(&by_id, &[], &[], &tuners), None, "nor by id");
        let other_tuner: HashSet<Uuid> = [other].into_iter().collect();
        assert_eq!(index.choose(&by_id, &[], &[], &other_tuner), None, "a tuner's number, by id, only in its own");
        assert_eq!(index.choose(&by_id, &[], &[], &none), Some((guide, "19651".to_owned())), "another guide by id");
    }

    #[test]
    fn a_guide_channel_matches_by_its_other_names() {
        let guide = Uuid::from_u128(9);
        let channel = NamedChannel {
            id: "bbc1.uk".into(),
            name: "BBC One".into(),
            other_keys: vec!["bbc1".into()],
            with_programs: true,
        };
        let index = GuideIndex {
            order: vec![guide],
            by_id: HashMap::new(),
            names: [(guide, GuideNames::new(&[channel]))].into_iter().collect(),
            with_programs: [(guide, "bbc1.uk".to_owned())].into_iter().collect(),
            stations: HashMap::new(),
        };
        assert_eq!(index.key_of(None, "BBC1", &|_| false), Some(loose_id("bbc1.uk")), "a feed named by another name");
        let none = HashSet::new();
        let named = [(Uuid::from_u128(1), "BBC 1 HD".to_owned())];
        assert_eq!(index.choose(&[], &named, &[], &none), Some((guide, "bbc1.uk".to_owned())));
        assert_eq!(index.key_of(None, "BBC One", &|_| false), Some(loose_id("bbc1.uk")), "and by its name");
    }

    /// A guide's channels by name, from `(id, name)` and which have programs
    /// (all, for `None`).
    fn guide_names(channels: &[(&str, &str)], with: Option<&[&str]>) -> GuideNames {
        let named: Vec<NamedChannel> = channels
            .iter()
            .map(|&(id, name)| NamedChannel {
                id: id.into(),
                name: name.into(),
                other_keys: Vec::new(),
                with_programs: with.is_none_or(|with| with.contains(&id)),
            })
            .collect();
        GuideNames::new(&named)
    }

    #[test]
    fn a_guide_channel_with_programs_is_found_by_name_before_one_without() {
        // As a provider lists them: a channel per stream, named as the
        // stream, with programs for some of them only.
        let channels = [
            ("MTVEsp.sp", "ES| MTV SD"),
            ("MTV.es", "ES| MTV HD"),
            ("Discovery.pl", "PL| DISCOVERY HD"),
            ("Empty.es", "ES| CUATRO"),
            ("Cuatro.es", "ES| CUATRO [LIVEEVENT]"),
            ("Loose.es", "ES| LOOSE"),
        ];
        let names = guide_names(&channels, Some(&["MTV.es", "Discovery.pl", "Cuatro.es"]));
        let find = |name: &str| names.find(&NameKeys::of(name), false);
        assert_eq!(find("ES| MTV ᴴᴰ").as_deref(), Some("MTV.es"));
        assert_eq!(find("ES| CUATRO").as_deref(), Some("Cuatro.es"));
        assert_eq!(find("PT| DISCOVERY HD"), None, "never another country's");
        assert_eq!(find("PL| Discovery HEVC").as_deref(), Some("Discovery.pl"));
        assert_eq!(find("ES| Loose").as_deref(), Some("Loose.es"), "with none else, one without");
        for nothing in ["", "()", "###", " "] {
            assert_eq!(find(nothing), None, "{nothing:?}");
        }
    }

    #[test]
    fn a_name_as_the_guide_writes_it_or_with_its_brackets_comes_first() {
        let channels = [
            ("cuatro.es", "ES| CUATRO"),
            ("cuatro-event.es", "ES| CUATRO [LIVEEVENT]"),
            ("kids-4k.fr", "FR| CANAL+ KIDS 4K"),
            ("kids.fr", "FR| CANAL+ KIDS FHD"),
            ("bbc1.lon", "BBC One"),
            ("bbc1.scot", "BBC One Scotland"),
            ("c5.uk", "Channel 5"),
            ("c5plus1.uk", "Channel 5 +1"),
        ];
        let names = guide_names(&channels, None);
        let find = |name: &str| names.find(&NameKeys::of(name), false);
        assert_eq!(find("es| cuatro [liveevent] ").as_deref(), Some("cuatro-event.es"));
        assert_eq!(find("ES| CUATRO").as_deref(), Some("cuatro.es"));
        assert_eq!(find("FR| CANAL+ KIDS FHD").as_deref(), Some("kids.fr"));
        assert_eq!(find("FR| CANAL+ KIDS HD").as_deref(), Some("kids-4k.fr"), "only alike: the first listed");
        assert_eq!(find("BBC One (Scotland)").as_deref(), Some("bbc1.scot"));
        assert_eq!(find("BBC One [Scotland] HD").as_deref(), Some("bbc1.scot"));
        assert_eq!(find("BBC One HD (backup)").as_deref(), Some("bbc1.lon"));
        assert_eq!(find("Channel 5 (Plus 1)").as_deref(), Some("c5plus1.uk"));
        assert_eq!(find("Channel 5 (backup)").as_deref(), Some("c5.uk"));
        let names = guide_names(&[("amc.us", "AMC (US)"), ("amcplus.us", "AMC+ (US)")], None);
        assert_eq!(names.find(&NameKeys::of("AMC+ [US] HD"), false).as_deref(), Some("amcplus.us"));
        assert_eq!(names.find(&NameKeys::of("AMC (US) HD"), false).as_deref(), Some("amc.us"));
    }

    #[test]
    fn channels_named_alike_only_without_their_brackets_are_a_guess() {
        let channels = [
            ("itv.lon", "ITV (London)"),
            ("itv.wales", "ITV (Wales)"),
            ("bbc1.hd", "UK| BBC One HD"),
            ("bbc1.backup", "UK| BBC One [Backup]"),
            ("one.hd", "UK| Sky One HD"),
            ("one.sd", "UK| Sky One SD"),
            ("empty.lon", "Channel 5 (London)"),
            ("c5.wales", "Channel 5 (Wales)"),
        ];
        let with: Vec<&str> = channels.iter().map(|(id, _)| *id).filter(|id| *id != "empty.lon").collect();
        let names = guide_names(&channels, Some(&with));
        let find = |name: &str| names.find(&NameKeys::of(name), false);
        assert_eq!(find("ITV (Granada)"), None, "which region would be a guess");
        assert_eq!(find("ITV HD"), None);
        assert_eq!(find("ITV (Wales) HD").as_deref(), Some("itv.wales"));
        // Taking its programs, a name finds the only one with them; merged
        // by, only one that weighs alike.
        assert_eq!(names.find(&NameKeys::of("Channel 5 (Granada)"), true), None, "another region isn't merged");
        assert_eq!(names.find(&NameKeys::of("UK| BBC One FHD"), true).as_deref(), Some("bbc1.hd"));
        assert_eq!(names.find(&NameKeys::of("UK| BBC One SD [Backup]"), true).as_deref(), Some("bbc1.hd"));
        // Nor is it merged with one that goes by that name otherwise.
        let mut named = vec![
            NamedChannel {
                id: "itv.lon".into(),
                name: "ITV (London)".into(),
                other_keys: Vec::new(),
                with_programs: true,
            },
            NamedChannel {
                id: "itv.granada".into(),
                name: "Granada TV".into(),
                other_keys: vec![match_key("ITV")],
                with_programs: true,
            },
        ];
        let names = GuideNames::new(&named);
        assert_eq!(names.find(&NameKeys::of("ITV (Granada)"), true), None);
        named.remove(0);
        let names = GuideNames::new(&named);
        assert_eq!(names.find(&NameKeys::of("ITV (Granada)"), true).as_deref(), Some("itv.granada"));
        assert_eq!(find("BBC One (UK)").as_deref(), Some("bbc1.hd"), "one named without brackets");
        assert_eq!(find("UK| Sky One").as_deref(), Some("one.hd"), "a quality is the same channel");
        assert_eq!(find("Channel 5 (Granada)").as_deref(), Some("c5.wales"), "the only one with programs");
        assert_eq!(find("UK| Sky One [Backup]").as_deref(), Some("one.hd"));

        let channels = [
            ("bbc1.uk", "BBC One (UK)"),
            ("bbc1.uk-backup", "BBC One (UK) [Backup]"),
            ("bbc1.scot", "UK| BBC One (Scotland)"),
            ("main.vip", "UK| Sky Sports Main Event [VIP]"),
            ("main.backup", "UK| Sky Sports Main Event [Backup 2]"),
            ("cuatro.es", "ES| CUATRO [Backup]"),
            ("cuatro-event.es", "ES| CUATRO [LIVEEVENT]"),
        ];
        let names = guide_names(&channels, None);
        assert_eq!(
            names.find(&NameKeys::of("UK| BBC One FHD"), false).as_deref(),
            Some("bbc1.uk"),
            "a region in brackets is no tag"
        );
        assert_eq!(
            names.find(&NameKeys::of("UK| Sky Sports Main Event HD"), false).as_deref(),
            Some("main.vip"),
            "streams are one"
        );
        assert_eq!(
            names.find(&NameKeys::of("ES| CUATRO HD"), false).as_deref(),
            Some("cuatro.es"),
            "a live event isn't a stream"
        );

        let channels = [
            ("bbc1.scot", "UK| BBC One (Scotland)"),
            ("bbc1.hd", "UK| BBC One HD"),
            ("espn.audio", "US| ESPN [Multi Audio]"),
            ("espn.subs", "US| ESPN (Multi-Sub)"),
            ("espn.ny", "US| ESPN (New York)"),
            ("c4.shift", "Channel 4 (+1 hour)"),
            ("c4.shift-lon", "Channel 4 (+1) (London)"),
        ];
        let names = guide_names(&channels, None);
        assert_eq!(names.find(&NameKeys::of("BBC One (UK)"), false).as_deref(), Some("bbc1.hd"));
        assert_eq!(
            names.find(&NameKeys::of("US| ESPN HD"), false).as_deref(),
            Some("espn.audio"),
            "streams with more said of them"
        );
        assert_eq!(names.find(&NameKeys::of("Channel 4 +1"), false).as_deref(), Some("c4.shift"));

        let names = guide_names(&[("ss.uk", "Sky Sports UK"), ("disc.uk", "Discovery (UK)")], None);
        assert_eq!(names.find(&NameKeys::of("Sky Sports (UK)"), false).as_deref(), Some("ss.uk"));
        assert_eq!(names.find(&NameKeys::of("Discovery UK"), false).as_deref(), Some("disc.uk"));
    }

    #[test]
    fn a_tuners_channel_merges_only_within_its_market() {
        let tuned = |provider: u128, number: &str, name: &str| Feed {
            provider: Uuid::from_u128(provider),
            name: name.into(),
            guide_key: Some(tuner_key(Some(number), name)),
            pinned: PIN_NONE,
            channel: None,
        };
        let feeds = [
            tuned(1, "7.1", "WLS-DT"),
            tuned(2, "7.1", "WLS-DT"),
            tuned(3, "7.1", "KABC-DT"),
            tuned(3, "7-1", "KABC-DT"),
        ];
        let c = cluster(&feeds, &mut ids());
        assert_eq!(c[0], c[1], "two tuners in one market");
        assert_ne!(c[0], c[2], "another market's 7.1");
        assert_eq!(c[2], c[3], "one number, written two ways");
        assert!(
            tuner_key(Some("7.1"), "WLS").contains(' ') && !loose_id("7.1 WLS").contains(' '),
            "never a guide's id"
        );
    }

    #[test]
    fn twins_share_a_name_across_regions() {
        let shown = [
            ("BBC 1 HD", Some("UK")),
            ("bbc 1 hd", Some("CA")),
            ("A&E HD", Some("CA")),
            ("A&E HD", Some("CA")),
            ("Dave", None),
            ("Dave", Some("UK")),
            ("ITV", Some("UK")),
            ("ITV", Some("GB")),
            ("TSN", Some("CAN")),
            ("TSN", Some("CA")),
        ];
        let twins = twins(shown.into_iter());
        let mut names: Vec<&str> = twins.iter().map(String::as_str).collect();
        names.sort_unstable();
        assert_eq!(names, ["bbc 1 hd", "dave"], "one country twice, or as UK and GB or CAN and CA, is no twin");
    }

    #[test]
    fn names_sort_by_the_rules_of_the_language() {
        fn sorted(language: Option<&str>, names: &[&'static str]) -> Vec<&'static str> {
            let order = name_order(language);
            let mut names = names.to_vec();
            names.sort_by(|a, b| order(a, b));
            names
        }
        assert_eq!(
            sorted(Some("fr"), &["Zapping", "émissions", "Enfants", "Sport"]),
            ["émissions", "Enfants", "Sport", "Zapping"]
        );
        assert_eq!(sorted(Some("sv"), &["Öst", "Zon", "Andra"]), ["Andra", "Zon", "Öst"], "Swedish puts Ö after Z");
        assert_eq!(sorted(Some("de"), &["Öst", "Zon", "Andra"]), ["Andra", "Öst", "Zon"], "German beside O");
        assert_eq!(sorted(None, &["beta", "Alpha", "Ångström"]), ["Alpha", "Ångström", "beta"], "Unicode's own");
        assert_eq!(sorted(Some("not a language!"), &["b", "a"]), ["a", "b"]);
    }

    #[test]
    fn a_channel_keeps_its_id() {
        let before = Uuid::from_u128(42);
        let mut feeds = vec![feed(1, "Dave", Some("dave")), feed(2, "Dave HD", Some("dave"))];
        feeds[0].channel = Some(before);
        feeds[1].channel = Some(before);
        let c = cluster(&feeds, &mut ids());
        assert_eq!((c[0], c[1]), (before, before));
    }
}
