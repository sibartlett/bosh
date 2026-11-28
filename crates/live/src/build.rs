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

use live_api::{GuideChannel, GuideChannelId, match_channel};
use uuid::Uuid;

use crate::guide::is_tuner;
use crate::names::{base_name, loose_id, match_key, number_key, time_shift};
use crate::{Live, LiveError};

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

/// A loose guide id without the qualities providers mark variants with,
/// for comparing a provider's variants only.
fn without_quality(id: &str) -> String {
    ["uhd", "fhd", "hd", "4k", "sd"].iter().fold(id.to_owned(), |id, mark| id.replace(mark, ""))
}

/// The guides, in the order channels take them, and what's in them.
pub(crate) struct GuideIndex {
    /// Guides in order.
    pub order: Vec<Uuid>,
    /// Each guide's channels: by loose id, and by name (when only one has
    /// it).
    by_id: HashMap<Uuid, HashMap<String, String>>,
    by_name: HashMap<Uuid, HashMap<String, Option<String>>>,
    /// The guide channels with programs.
    with_programs: HashSet<(Uuid, String)>,
    /// Each guide's channels with a call sign or numbers, for matching a
    /// tuner's channels ([`match_channel`]).
    stations: HashMap<Uuid, Vec<GuideChannel>>,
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
        let rows = sqlx::query!(
            r#"SELECT guide AS "guide: Uuid", channel, name, match_key, call_sign, numbers FROM live_guide_channels"#
        )
        .fetch_all(db)
        .await?;
        let mut by_id: HashMap<Uuid, HashMap<String, String>> = HashMap::new();
        let mut by_name: HashMap<Uuid, HashMap<String, Option<String>>> = HashMap::new();
        let mut stations: HashMap<Uuid, Vec<GuideChannel>> = HashMap::new();
        for row in rows {
            let numbers: Vec<String> = serde_json::from_str(&row.numbers).unwrap_or_default();
            if row.call_sign.is_some() || !numbers.is_empty() {
                stations.entry(row.guide).or_default().push(GuideChannel {
                    id: GuideChannelId(row.channel.clone()),
                    name: row.name,
                    call_sign: row.call_sign,
                    numbers,
                    affiliate: None,
                    logo: None,
                });
            }
            by_id.entry(row.guide).or_default().insert(loose_id(&row.channel), row.channel.clone());
            if !row.match_key.is_empty() {
                by_name
                    .entry(row.guide)
                    .or_default()
                    .entry(row.match_key)
                    .and_modify(|c| {
                        if c.as_deref() != Some(row.channel.as_str()) {
                            *c = None;
                        }
                    })
                    .or_insert(Some(row.channel));
            }
        }
        let with_programs = sqlx::query!(r#"SELECT DISTINCT guide AS "guide: Uuid", channel FROM live_programs"#)
            .fetch_all(db)
            .await?
            .into_iter()
            .map(|r| (r.guide, r.channel))
            .collect();
        Ok(Self { order: order_unique, by_id, by_name, with_programs, stations })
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
        let key = match_key(name);
        self.order.iter().find_map(|guide| self.by_name.get(guide)?.get(&key)?.as_deref().map(loose_id))
    }

    /// The first guide, in order, with programs for a channel whose feeds
    /// point to `keys` or are named `names`, or whose tuners' channels
    /// (`tuned`: a number and a name) are its stations; and that guide's
    /// channel.
    pub fn choose(&self, keys: &[String], names: &[String], tuned: &[(Option<&str>, &str)]) -> Option<(Uuid, String)> {
        for guide in &self.order {
            let found = keys
                .iter()
                .find_map(|k| self.by_id.get(guide)?.get(k).cloned())
                .or_else(|| names.iter().find_map(|n| self.by_name.get(guide)?.get(&match_key(n))?.clone()))
                .or_else(|| {
                    let stations = self.stations.get(guide)?;
                    tuned.iter().find_map(|(number, name)| Some(match_channel(stations, *number, name)?.0.id.0.clone()))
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
    /// Makes channels of the feeds again, and everything that follows.
    pub async fn rebuild(&self) -> Result<(), LiveError> {
        let _one = self.0.building.lock().await;
        let index = GuideIndex::load(self).await?;
        let db = self.0.db.read();
        let rows = sqlx::query!(
            r#"SELECT f.provider AS "provider: Uuid", f.feed_id, f.name, f.number, f.source_group, f.logo,
                      f.guide_id, f.quality, f.pinned, f.channel_id AS "channel: Uuid", f.missing_since,
                      f.offline_since, f.unplayable_since, p.choosing, p.subscription,
                      c.integration AS "integration?"
               FROM live_feeds f JOIN live_providers p ON p.connection_id = f.provider
               LEFT JOIN connections c ON c.id = f.provider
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
                guide_key: index
                    .key_of(r.guide_id.as_deref(), &r.name, &|id: &str| index.knows(id) || !placeholders.contains(id)),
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
            name: String,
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
            // Its fields come from the first feed of a provider that's been
            // chosen from: one still being chosen from hides nothing.
            let Some(first) = members.iter().find(|m| m.choosing == 0).or_else(|| members.first()) else { continue };
            let before = existing.get(&id);
            let set_group = before.and_then(|b| b.set_group);
            let group = set_group.or_else(|| sources.get(&(first.provider, first.source_group.clone())).copied());
            let number = before.and_then(|b| b.set_number.clone()).or_else(|| first.number.clone());
            let name = before.and_then(|b| b.set_name.clone()).unwrap_or_else(|| first.name.clone());
            let logo = members.iter().find_map(|m| m.logo.clone().map(|l| (m.provider, l)));
            let quality = members.iter().filter_map(|m| m.quality.as_deref()).max_by_key(|q| quality_rank(q));
            let keys: Vec<String> =
                members.iter().filter_map(|m| m.guide_id.as_deref().map(loose_id)).filter(|k| !k.is_empty()).collect();
            let names: Vec<String> = members.iter().map(|m| m.name.clone()).collect();
            let tuned: Vec<(Option<&str>, &str)> = members
                .iter()
                .filter(|m| m.integration.as_deref().is_some_and(is_tuner))
                .map(|m| (m.number.as_deref(), m.name.as_str()))
                .collect();
            let guide = match before.and_then(|b| b.set_guide.zip(b.set_guide_channel.clone())) {
                Some(set) => Some(set),
                None => index.choose(&keys, &names, &tuned),
            };
            let live_feed = members.iter().any(|m| m.missing_since.is_none() && m.choosing == 0);
            // A lapsed account's feeds are offline until it's renewed.
            let offline = members.iter().all(|m| {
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

        let now = self.now();
        let mut tx = self.0.db.write().await?;
        for (rank, m) in made.iter().enumerate() {
            let rank = i64::try_from(rank).unwrap_or(i64::MAX);
            let number_key = number_key(m.number.as_deref());
            let (logo_provider, logo_url) = m.logo.clone().unzip();
            let (guide, guide_channel) = m.guide.clone().unzip();
            let shown = i64::from(m.shown);
            let offline = i64::from(m.offline);
            let search_name = m.name.to_lowercase();
            if !existing.contains_key(&m.id) {
                sqlx::query!("INSERT INTO live_channels (id, name, created) VALUES (?1, ?2, ?3)", m.id, m.name, now)
                    .execute(&mut *tx)
                    .await?;
            }
            let logo_changed = existing.get(&m.id).is_none_or(|b| b.logo_url != logo_url);
            sqlx::query!(
                "UPDATE live_channels SET name = ?2, number = ?3, number_key = ?4, group_id = ?5,
                     logo_provider = ?6, logo_url = ?7, logo_hash = CASE WHEN ?8 THEN NULL ELSE logo_hash END,
                     quality = ?9, guide = ?10, guide_channel = ?11, shown = ?12, offline = ?13, rank = ?14,
                     search_name = ?15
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
                search_name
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
        Ok(())
    }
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

/// The groups in Group order: the administrators' first, then as the
/// providers list them, by the providers' order, a provider with Sort A to
/// Z having its groups by name in the places they take.
pub(crate) async fn load_groups(live: &Live) -> Result<Vec<RankedGroup>, LiveError> {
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
    let name_of: HashMap<Uuid, String> = groups.iter().map(|g| (g.id, g.name.to_lowercase())).collect();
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
            run.sort_by(|a, b| name_of.get(a).cmp(&name_of.get(b)));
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
    let mut rest: Vec<&_> = groups.iter().filter(|g| !seen.contains(&g.id) && !ordered.contains(&g.id)).collect();
    rest.sort_by_key(|g| g.name.to_lowercase());
    ordered.extend(rest.iter().map(|g| g.id));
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
            call_sign: Some(call_sign.into()),
            numbers: vec![number.into()],
            affiliate: None,
            logo: None,
        };
        let index = GuideIndex {
            order: vec![guide],
            by_id: HashMap::new(),
            by_name: HashMap::new(),
            with_programs: [(guide, "19651".to_owned()), (guide, "11299".to_owned())].into_iter().collect(),
            stations: [(guide, vec![station("19651", "WLSDT", "7.1"), station("11299", "WTTWDT", "11.1")])]
                .into_iter()
                .collect(),
        };
        assert_eq!(index.choose(&[], &[], &[(Some("7.1"), "ABC")]), Some((guide, "19651".to_owned())), "by number");
        assert_eq!(index.choose(&[], &[], &[(None, "WTTW-HD")]), Some((guide, "11299".to_owned())), "by call sign");
        assert_eq!(index.choose(&[], &["WLS".to_owned()], &[]), None, "not a tuner's: never by station");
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
