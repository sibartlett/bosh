//! What administrators change (live.md#the-lineup): the lineup editor's
//! list, filtered and counted, with its bulk changes; merging channels,
//! splitting a feed off and keeping two apart, each kept on the feeds so it
//! survives refreshes; a channel's fields set by hand; groups renamed,
//! merged, hidden, ordered and picked to start on; and a large provider's
//! choice of regions and groups.

use std::collections::{BTreeMap, HashMap};

use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::build::{PIN_ALONE, PIN_HELD, PIN_NONE};
use crate::names::{left_out_at_first, one_region, region_row, region_spellings};
use crate::{GROUPS_AT_MOST, Live, LiveError, NAME_AT_MOST, PAGE_AT_MOST, PINS_AT_MOST, invalid};

/// The most channels a bulk change writes in one statement.
const BULK_PART: usize = 1_000;

/// A channel's state, for the editor's filter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Shown,
    /// Not shown: by hand, its group hidden, or its provider being chosen
    /// from.
    Hidden,
    NoGuide,
    /// Every feed missing or offline.
    Offline,
}

/// What the lineup editor lists.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct EditorFilter {
    pub provider: Option<Uuid>,
    /// A region, as groups' names give it, or another way to write its country.
    pub region: Option<String>,
    /// Only channels whose group has no region, or that have no group.
    #[serde(default)]
    pub no_region: bool,
    pub group: Option<Uuid>,
    pub state: Option<State>,
    /// Channels whose name holds this, or whose number it is.
    pub q: Option<String>,
}

/// A feed, in the editor.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EditorFeed {
    pub provider: Uuid,
    /// The provider's own id for it.
    pub feed_id: String,
    pub name: String,
    pub quality: Option<String>,
    /// The provider stopped listing it.
    pub missing: bool,
    /// `none`, `held` (merged or kept apart by hand) or `alone` (split
    /// off).
    pub pinned: &'static str,
}

/// A channel, in the editor.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EditorChannel {
    pub id: Uuid,
    /// As people see it: cleaned of its region, or as renamed. Its feeds
    /// keep their providers' names.
    pub name: String,
    /// The region cleaned off its name; null when there was none, or it
    /// was renamed.
    pub region: Option<String>,
    /// Another shown channel has its name from another region.
    pub twin: bool,
    pub number: Option<String>,
    pub group: Option<Uuid>,
    pub shown: bool,
    /// Hidden by hand.
    pub hidden: bool,
    pub offline: bool,
    /// The guide it takes its programs from, and that guide's channel.
    pub guide: Option<Uuid>,
    pub guide_channel: Option<String>,
    /// The fields set by hand: `name`, `number`, `group`, `guide`.
    pub set: Vec<&'static str>,
    pub logo: bool,
    /// The plate its logo sits on, once fetched ([`crate::LogoPlate`]).
    pub logo_plate: Option<crate::LogoPlate>,
    pub feeds: Vec<EditorFeed>,
    /// Channels it's kept apart from.
    pub apart: Vec<Uuid>,
}

/// How many channels of each state the filter's other parts match.
#[derive(Debug, Clone, Default, Serialize, ToSchema)]
pub struct LineupCounts {
    pub all: i64,
    pub shown: i64,
    pub hidden: i64,
    pub no_guide: i64,
    pub offline: i64,
}

/// A page of the lineup editor.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct EditorPage {
    pub items: Vec<EditorChannel>,
    pub next: Option<String>,
    pub total: i64,
    pub counts: LineupCounts,
}

/// A change to a channel, by hand: what isn't sent stays.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ChannelChange {
    /// Its name; empty for its first feed's again.
    pub name: Option<String>,
    /// Its number; empty for its first feed's again.
    pub number: Option<String>,
    pub group: Option<Uuid>,
    /// Its group from its first feed again.
    #[serde(default)]
    pub clear_group: bool,
    /// Its guide, and that guide's channel.
    pub guide: Option<Uuid>,
    pub guide_channel: Option<String>,
    /// Its guide chosen again as the lineup has it.
    #[serde(default)]
    pub clear_guide: bool,
    pub hidden: Option<bool>,
}

/// Two channels kept apart.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Apart {
    pub a: Uuid,
    pub b: Uuid,
}

/// A group, as administrators see it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GroupEdit {
    pub id: Uuid,
    pub name: String,
    pub region: Option<String>,
    pub renamed: bool,
    pub hidden: bool,
    /// A large provider's, new since the choice.
    pub is_new: bool,
    pub start_here: bool,
    /// Its place in the administrators' order, if dragged into it.
    pub admin_position: Option<i64>,
    /// Its shown channels.
    pub channels: i64,
    /// The providers whose groups it's made of.
    pub providers: Vec<Uuid>,
}

/// The most groups [`Live::change_groups`] takes at once: every group
/// there can be ([`GROUPS_AT_MOST`]), so a change to many is never sent in
/// parts, and is made whole or not at all.
pub const GROUPS_AT_ONCE: usize = GROUPS_AT_MOST;

/// A change to a group: what isn't sent stays.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupChange {
    pub name: Option<String>,
    pub hidden: Option<bool>,
    pub start_here: Option<bool>,
    /// Looked over: no longer new.
    #[serde(default)]
    pub seen: bool,
}

/// A group in a large provider's choice.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChoiceGroup {
    pub id: Uuid,
    pub name: String,
    /// Its region as its own name gives it: `CAN` in the region `CA`.
    pub region: Option<String>,
    /// The provider's channels in it.
    pub channels: i64,
    /// Shown now.
    pub chosen: bool,
    /// What the choice starts with: the server's country, without its
    /// adult, shopping and radio groups.
    pub suggested: bool,
}

/// A region in a large provider's choice; no region for groups without one.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChoiceRegion {
    /// As its groups' names give it. A country they write more than one way
    /// (`CA` and `CAN`) is one region, by the shortest.
    pub region: Option<String>,
    pub channels: i64,
    pub groups: Vec<ChoiceGroup>,
}

fn pin_name(pinned: i64) -> &'static str {
    match pinned {
        PIN_HELD => "held",
        PIN_ALONE => "alone",
        _ => "none",
    }
}

fn clean_text(text: &str, field: &'static str) -> Result<Option<String>, LiveError> {
    let text: String = text.chars().filter(|c| !c.is_control()).collect::<String>().trim().to_owned();
    if text.chars().count() > NAME_AT_MOST {
        return Err(invalid(field, "liveTv.invalid.tooLong"));
    }
    Ok((!text.is_empty()).then_some(text))
}

/// A filter, as its queries take it.
struct Bound {
    provider: Option<Uuid>,
    /// Every way its region is written, as a JSON array.
    region: Option<String>,
    no_region: bool,
    group: Option<Uuid>,
    state: Option<&'static str>,
    /// The name to find, as a LIKE pattern, and the number it may be.
    like: Option<String>,
    number: Option<String>,
}

impl Bound {
    fn new(filter: &EditorFilter) -> Result<Self, LiveError> {
        // A region and no region match nothing: said, rather than an empty page.
        if filter.no_region && filter.region.is_some() {
            return Err(invalid("no_region", "liveTv.invalid.regionAndNoRegion"));
        }
        let state = filter.state.map(|s| match s {
            State::Shown => "shown",
            State::Hidden => "hidden",
            State::NoGuide => "no_guide",
            State::Offline => "offline",
        });
        let (like, number) = crate::view::search_of(filter.q.as_deref());
        Ok(Self {
            provider: filter.provider,
            region: filter.region.as_deref().map(|r| serde_json::json!(region_spellings(r)).to_string()),
            no_region: filter.no_region,
            group: filter.group,
            state,
            like,
            number,
        })
    }

    /// Narrowed to groups: the channels are read from those groups'.
    fn by_group(&self) -> bool {
        self.group.is_some() || self.region.is_some() || self.no_region
    }

    /// Shown, or hidden: the channels are read from those of that state,
    /// in lineup order, a page stopping once it's full; otherwise from
    /// every channel in lineup order. Each way is a query of its own, the
    /// one SQLite can plan well for the filters given: one query written
    /// for every filter reads every channel.
    fn shown(&self) -> Option<i64> {
        match self.state {
            Some("shown") => Some(1),
            Some("hidden") => Some(0),
            _ => None,
        }
    }

    /// Nothing but a state: the counts are of every channel.
    fn unfiltered(&self) -> bool {
        !self.by_group() && self.provider.is_none() && self.like.is_none()
    }
}

impl Live {
    /// A page of the lineup editor, every channel, shown or not.
    pub async fn lineup(
        &self,
        filter: &EditorFilter,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<EditorPage, LiveError> {
        let offset = match cursor {
            None => 0,
            Some(c) => c.parse::<i64>().ok().filter(|n| *n >= 0).ok_or(invalid("cursor", "liveTv.invalid.cursor"))?,
        };
        let limit = i64::from(limit.clamp(1, PAGE_AT_MOST));
        let bound = Bound::new(filter)?;
        let ids = self.lineup_ids(&bound, limit, offset).await?;
        let counts = self.lineup_counts(&bound).await?;
        let total = match filter.state {
            None => counts.all,
            Some(State::Shown) => counts.shown,
            Some(State::Hidden) => counts.hidden,
            Some(State::NoGuide) => counts.no_guide,
            Some(State::Offline) => counts.offline,
        };
        // The next page starts after the rows read, though a channel merged
        // away since may have been passed over.
        let read = offset + i64::try_from(ids.len()).unwrap_or(0);
        let next = (read < total && !ids.is_empty()).then(|| read.to_string());
        let items = self.editor_channels(&ids).await?;
        Ok(EditorPage { items, next, total, counts })
    }

    /// The channels the filter matches, in lineup order: `limit` of them
    /// from `offset`, or every one for a limit of -1.
    async fn lineup_ids(&self, f: &Bound, limit: i64, offset: i64) -> Result<Vec<Uuid>, LiveError> {
        let db = self.0.db.read();
        let ids = if f.by_group() {
            sqlx::query_scalar!(
                r#"SELECT c.id AS "id: Uuid" FROM live_channels c
                   WHERE (c.group_id IN (SELECT g.id FROM live_groups g
                                         WHERE (?3 IS NULL OR g.id = ?3)
                                           AND (?2 IS NULL OR g.region IN (SELECT value FROM json_each(?2)))
                                           AND (?9 = 0 OR g.region IS NULL))
                          OR (?9 = 1 AND ?3 IS NULL AND c.group_id IS NULL))
                     AND (?1 IS NULL OR EXISTS (SELECT 1 FROM live_feeds f WHERE f.provider = ?1 AND f.channel_id = c.id))
                     AND (?4 IS NULL
                          OR (?4 = 'shown' AND c.shown = 1)
                          OR (?4 = 'hidden' AND c.shown = 0 AND c.offline = 0)
                          OR (?4 = 'no_guide' AND c.guide IS NULL)
                          OR (?4 = 'offline' AND c.offline = 1))
                     AND (?5 IS NULL OR c.search_name LIKE ?5 ESCAPE '\' OR c.number = ?6)
                   ORDER BY c.rank LIMIT ?7 OFFSET ?8"#,
                f.provider,
                f.region,
                f.group,
                f.state,
                f.like,
                f.number,
                limit,
                offset,
                f.no_region
            )
            .fetch_all(db)
            .await?
        } else if let Some(shown) = f.shown() {
            sqlx::query_scalar!(
                r#"SELECT c.id AS "id: Uuid" FROM live_channels c
                   WHERE c.shown = ?2 AND (?2 = 1 OR c.offline = 0)
                     AND (?1 IS NULL OR EXISTS (SELECT 1 FROM live_feeds f WHERE f.provider = ?1 AND f.channel_id = c.id))
                     AND (?3 IS NULL OR c.search_name LIKE ?3 ESCAPE '\' OR c.number = ?4)
                   ORDER BY c.rank LIMIT ?5 OFFSET ?6"#,
                f.provider,
                shown,
                f.like,
                f.number,
                limit,
                offset
            )
            .fetch_all(db)
            .await?
        } else {
            sqlx::query_scalar!(
                r#"SELECT c.id AS "id: Uuid" FROM live_channels c
                   WHERE (?1 IS NULL OR EXISTS (SELECT 1 FROM live_feeds f WHERE f.provider = ?1 AND f.channel_id = c.id))
                     AND (?2 IS NULL
                          OR (?2 = 'shown' AND c.shown = 1)
                          OR (?2 = 'hidden' AND c.shown = 0 AND c.offline = 0)
                          OR (?2 = 'no_guide' AND c.guide IS NULL)
                          OR (?2 = 'offline' AND c.offline = 1))
                     AND (?3 IS NULL OR c.search_name LIKE ?3 ESCAPE '\' OR c.number = ?4)
                   ORDER BY c.rank LIMIT ?5 OFFSET ?6"#,
                f.provider,
                f.state,
                f.like,
                f.number,
                limit,
                offset
            )
            .fetch_all(db)
            .await?
        };
        Ok(ids)
    }

    /// How many channels of each state the filter's other parts match:
    /// counted by shown and offline, with how many have a guide, then
    /// added up.
    async fn lineup_counts(&self, f: &Bound) -> Result<LineupCounts, LiveError> {
        let db = self.0.db.read();
        let rows: Vec<(i64, i64, i64, i64)> = if f.by_group() {
            sqlx::query!(
                r#"SELECT c.shown, c.offline, COUNT(*) AS "n!: i64", COUNT(c.guide) AS "guided!: i64"
                   FROM live_channels c
                   WHERE (c.group_id IN (SELECT g.id FROM live_groups g
                                         WHERE (?3 IS NULL OR g.id = ?3)
                                           AND (?2 IS NULL OR g.region IN (SELECT value FROM json_each(?2)))
                                           AND (?6 = 0 OR g.region IS NULL))
                          OR (?6 = 1 AND ?3 IS NULL AND c.group_id IS NULL))
                     AND (?1 IS NULL OR EXISTS (SELECT 1 FROM live_feeds f WHERE f.provider = ?1 AND f.channel_id = c.id))
                     AND (?4 IS NULL OR c.search_name LIKE ?4 ESCAPE '\' OR c.number = ?5)
                   GROUP BY c.shown, c.offline"#,
                f.provider,
                f.region,
                f.group,
                f.like,
                f.number,
                f.no_region
            )
            .fetch_all(db)
            .await?
            .into_iter()
            .map(|r| (r.shown, r.offline, r.n, r.guided))
            .collect()
        } else if f.unfiltered() {
            sqlx::query!(
                r#"SELECT shown, offline, COUNT(*) AS "n!: i64", COUNT(guide) AS "guided!: i64"
                   FROM live_channels GROUP BY shown, offline"#
            )
            .fetch_all(db)
            .await?
            .into_iter()
            .map(|r| (r.shown, r.offline, r.n, r.guided))
            .collect()
        } else {
            sqlx::query!(
                r#"SELECT c.shown, c.offline, COUNT(*) AS "n!: i64", COUNT(c.guide) AS "guided!: i64"
                   FROM live_channels c
                   WHERE (?1 IS NULL OR c.id IN (SELECT f.channel_id FROM live_feeds f WHERE f.provider = ?1))
                     AND (?2 IS NULL OR c.search_name LIKE ?2 ESCAPE '\' OR c.number = ?3)
                   GROUP BY c.shown, c.offline"#,
                f.provider,
                f.like,
                f.number
            )
            .fetch_all(db)
            .await?
            .into_iter()
            .map(|r| (r.shown, r.offline, r.n, r.guided))
            .collect()
        };
        let mut counts = LineupCounts::default();
        for (shown, offline, n, guided) in rows {
            counts.all += n;
            if shown == 1 {
                counts.shown += n;
            } else if offline == 0 {
                counts.hidden += n;
            }
            counts.no_guide += n - guided;
            if offline == 1 {
                counts.offline += n;
            }
        }
        Ok(counts)
    }

    /// One channel, as the editor shows it.
    pub async fn editor_channel(&self, id: Uuid) -> Result<Option<EditorChannel>, LiveError> {
        Ok(self.editor_channels(&[id]).await?.pop())
    }

    /// Channels, as the editor shows them, in the order given; those no
    /// longer there are passed over. Three queries, however many.
    async fn editor_channels(&self, ids: &[Uuid]) -> Result<Vec<EditorChannel>, LiveError> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let db = self.0.db.read();
        let list = catalog::ids_json(ids);
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", name, region, twin, number, group_id AS "group_id: Uuid", shown, hidden, offline,
                      guide AS "guide: Uuid", guide_channel, set_name, set_number, set_group AS "set_group: Uuid",
                      set_guide AS "set_guide: Uuid", logo_url IS NOT NULL AS "logo!: bool", logo_plate
               FROM live_channels WHERE id IN (SELECT unhex(value) FROM json_each(?1))"#,
            list
        )
        .fetch_all(db)
        .await?;
        let feeds = sqlx::query!(
            r#"SELECT f.channel_id AS "channel!: Uuid", f.provider AS "provider: Uuid", f.feed_id, f.name, f.quality,
                      f.missing_since, f.pinned
               FROM live_feeds f JOIN live_providers p ON p.connection_id = f.provider
               WHERE f.channel_id IN (SELECT unhex(value) FROM json_each(?1)) ORDER BY p.position, f.position"#,
            list
        )
        .fetch_all(db)
        .await?;
        let apart = sqlx::query!(
            r#"SELECT channel_a AS "a: Uuid", channel_b AS "b: Uuid" FROM live_apart
               WHERE channel_a IN (SELECT unhex(value) FROM json_each(?1))
                  OR channel_b IN (SELECT unhex(value) FROM json_each(?1))"#,
            list
        )
        .fetch_all(db)
        .await?;
        let mut feeds_of: HashMap<Uuid, Vec<EditorFeed>> = HashMap::new();
        for f in feeds {
            feeds_of.entry(f.channel).or_default().push(EditorFeed {
                provider: f.provider,
                feed_id: f.feed_id,
                name: f.name,
                quality: f.quality,
                missing: f.missing_since.is_some(),
                pinned: pin_name(f.pinned),
            });
        }
        let mut apart_of: HashMap<Uuid, Vec<Uuid>> = HashMap::new();
        for pair in apart {
            apart_of.entry(pair.a).or_default().push(pair.b);
            apart_of.entry(pair.b).or_default().push(pair.a);
        }
        let mut by_id: HashMap<Uuid, EditorChannel> = HashMap::with_capacity(rows.len());
        for c in rows {
            let mut set = Vec::new();
            if c.set_name.is_some() {
                set.push("name");
            }
            if c.set_number.is_some() {
                set.push("number");
            }
            if c.set_group.is_some() {
                set.push("group");
            }
            if c.set_guide.is_some() {
                set.push("guide");
            }
            by_id.insert(
                c.id,
                EditorChannel {
                    id: c.id,
                    name: c.name,
                    region: c.region,
                    twin: c.twin != 0,
                    number: c.number,
                    group: c.group_id,
                    shown: c.shown != 0,
                    hidden: c.hidden != 0,
                    offline: c.offline != 0,
                    guide: c.guide,
                    guide_channel: c.guide_channel,
                    set,
                    logo: c.logo,
                    logo_plate: crate::LogoPlate::named(c.logo_plate.as_deref()),
                    feeds: feeds_of.remove(&c.id).unwrap_or_default(),
                    apart: apart_of.remove(&c.id).unwrap_or_default(),
                },
            );
        }
        Ok(ids.iter().filter_map(|id| by_id.remove(id)).collect())
    }

    /// Every channel the filter matches, for a bulk change to "all
    /// matching".
    pub async fn matching(&self, filter: &EditorFilter) -> Result<Vec<Uuid>, LiveError> {
        self.lineup_ids(&Bound::new(filter)?, -1, 0).await
    }

    /// Hides or shows channels by hand, or puts them in a group.
    pub async fn bulk(&self, ids: &[Uuid], hidden: Option<bool>, group: Option<Uuid>) -> Result<usize, LiveError> {
        if let Some(group) = group {
            self.group_exists(group).await?;
        }
        let hidden = hidden.map(i64::from);
        let mut tx = self.0.db.write().await?;
        let mut changed = 0;
        // In parts, so a lineup's every channel isn't one statement.
        for part in ids.chunks(BULK_PART) {
            let list = catalog::ids_json(part);
            let done = sqlx::query!(
                "UPDATE live_channels SET hidden = COALESCE(?2, hidden), set_group = COALESCE(?3, set_group)
                 WHERE id IN (SELECT unhex(value) FROM json_each(?1))",
                list,
                hidden,
                group
            )
            .execute(&mut *tx)
            .await?;
            changed += usize::try_from(done.rows_affected()).unwrap_or(0);
        }
        tx.commit().await?;
        self.rebuild().await?;
        Ok(changed)
    }

    async fn group_exists(&self, group: Uuid) -> Result<(), LiveError> {
        let found = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM live_groups WHERE id = ?1"#, group)
            .fetch_optional(self.0.db.read())
            .await?;
        found.map(|_| ()).ok_or(invalid("group", "liveTv.invalid.noSuchGroup"))
    }

    /// Sets a channel's fields by hand.
    pub async fn change_channel(&self, id: Uuid, change: ChannelChange) -> Result<EditorChannel, LiveError> {
        let name = change.name.as_deref().map(|n| clean_text(n, "name")).transpose()?;
        let number = change.number.as_deref().map(|n| clean_text(n, "number")).transpose()?;
        if let Some(group) = change.group {
            self.group_exists(group).await?;
        }
        if change.guide.is_some() != change.guide_channel.is_some() {
            return Err(invalid("guide_channel", "liveTv.invalid.guideChannel"));
        }
        if let (Some(guide), Some(channel)) = (change.guide, change.guide_channel.as_deref()) {
            let found = sqlx::query_scalar!(
                r#"SELECT 1 AS "one!: i64" FROM live_guide_channels WHERE guide = ?1 AND channel = ?2"#,
                guide,
                channel
            )
            .fetch_optional(self.0.db.read())
            .await?;
            if found.is_none() {
                return Err(invalid("guide_channel", "liveTv.invalid.guideChannel"));
            }
        }
        let (name_sent, number_sent) = (name.is_some(), number.is_some());
        let (name, number) = (name.flatten(), number.flatten());
        let hidden = change.hidden.map(i64::from);
        let mut tx = self.0.db.write().await?;
        let done = sqlx::query!(
            "UPDATE live_channels SET
                 set_name = CASE WHEN ?2 THEN ?3 ELSE set_name END,
                 set_number = CASE WHEN ?4 THEN ?5 ELSE set_number END,
                 set_group = CASE WHEN ?6 THEN NULL ELSE COALESCE(?7, set_group) END,
                 set_guide = CASE WHEN ?8 THEN NULL ELSE COALESCE(?9, set_guide) END,
                 set_guide_channel = CASE WHEN ?8 THEN NULL ELSE COALESCE(?10, set_guide_channel) END,
                 hidden = COALESCE(?11, hidden)
             WHERE id = ?1",
            id,
            name_sent,
            name,
            number_sent,
            number,
            change.clear_group,
            change.group,
            change.clear_guide,
            change.guide,
            change.guide_channel,
            hidden
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        if done.rows_affected() == 0 {
            return Err(LiveError::NotFound("channel"));
        }
        self.rebuild().await?;
        self.editor_channel(id).await?.ok_or(LiveError::NotFound("channel"))
    }

    /// Merges `channels` into the first: their feeds held to it for good,
    /// and favorites on the others moved to it.
    pub async fn merge(&self, channels: &[Uuid]) -> Result<EditorChannel, LiveError> {
        let Some((&into, others)) = channels.split_first() else {
            return Err(invalid("channels", "liveTv.invalid.mergeTwo"));
        };
        if others.is_empty() || others.contains(&into) {
            return Err(invalid("channels", "liveTv.invalid.mergeTwo"));
        }
        // Held while feeds are moved, so a rebuild reading them before
        // can't write its channels over these.
        let held = self.0.building.lock().await;
        let mut tx = self.0.db.write().await?;
        for id in channels {
            let found = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM live_channels WHERE id = ?1"#, id)
                .fetch_optional(&mut *tx)
                .await?;
            if found.is_none() {
                return Err(LiveError::NotFound("channel"));
            }
        }
        for id in channels {
            sqlx::query!(
                "UPDATE live_feeds SET channel_id = ?2, pinned = ?3 WHERE channel_id = ?1",
                id,
                into,
                PIN_HELD
            )
            .execute(&mut *tx)
            .await?;
        }
        for id in others {
            sqlx::query!(
                "INSERT OR IGNORE INTO live_favorites (profile_id, channel_id, added)
                 SELECT profile_id, ?2, added FROM live_favorites WHERE channel_id = ?1",
                id,
                into
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "INSERT OR IGNORE INTO live_recent (profile_id, channel_id, watched)
                 SELECT profile_id, ?2, watched FROM live_recent WHERE channel_id = ?1",
                id,
                into
            )
            .execute(&mut *tx)
            .await?;
            // The home's plays this week count for the channel it's merged into.
            sqlx::query!(
                "INSERT INTO live_plays (channel_id, day, plays)
                 SELECT ?2, day, plays FROM live_plays WHERE channel_id = ?1
                 ON CONFLICT (channel_id, day) DO UPDATE SET plays = plays + excluded.plays",
                id,
                into
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("DELETE FROM live_plays WHERE channel_id = ?1", id).execute(&mut *tx).await?;
            sqlx::query!("DELETE FROM live_apart WHERE (channel_a = ?1 AND channel_b = ?2) OR (channel_a = ?2 AND channel_b = ?1)", id, into)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        drop(held);
        self.rebuild().await?;
        self.editor_channel(into).await?.ok_or(LiveError::NotFound("channel"))
    }

    /// Splits a provider's feed off into a channel of its own, for good.
    pub async fn split(&self, provider: Uuid, feed: &str) -> Result<EditorChannel, LiveError> {
        let id = self.0.context.new_id();
        let now = self.now();
        let held = self.0.building.lock().await;
        let mut tx = self.0.db.write().await?;
        let name = sqlx::query_scalar!(
            "SELECT name FROM live_feeds WHERE provider = ?1 AND feed_id = ?2 AND divider = 0",
            provider,
            feed
        )
        .fetch_optional(&mut *tx)
        .await?
        .ok_or(LiveError::NotFound("feed"))?;
        let search_name = catalog::alike(&name);
        let (cleaned, region) = crate::names::clean_channel(&name);
        let name = if cleaned.is_empty() { name } else { cleaned };
        sqlx::query!(
            "INSERT INTO live_channels (id, name, region, search_name, created) VALUES (?1, ?2, ?3, ?4, ?5)",
            id,
            name,
            region,
            search_name,
            now
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!(
            "UPDATE live_feeds SET channel_id = ?3, pinned = ?4 WHERE provider = ?1 AND feed_id = ?2",
            provider,
            feed,
            id,
            PIN_ALONE
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        drop(held);
        self.rebuild().await?;
        self.editor_channel(id).await?.ok_or(LiveError::NotFound("channel"))
    }

    /// Keeps two channels apart for good: each one's feeds held to it.
    pub async fn keep_apart(&self, a: Uuid, b: Uuid) -> Result<Apart, LiveError> {
        if a == b {
            return Err(invalid("channels", "liveTv.invalid.mergeTwo"));
        }
        let (a, b) = if a < b { (a, b) } else { (b, a) };
        let held = self.0.building.lock().await;
        let mut tx = self.0.db.write().await?;
        for id in [a, b] {
            let found = sqlx::query_scalar!(r#"SELECT 1 AS "one!: i64" FROM live_channels WHERE id = ?1"#, id)
                .fetch_optional(&mut *tx)
                .await?;
            if found.is_none() {
                return Err(LiveError::NotFound("channel"));
            }
            sqlx::query!(
                "UPDATE live_feeds SET pinned = ?2 WHERE channel_id = ?1 AND pinned = ?3",
                id,
                PIN_HELD,
                PIN_NONE
            )
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query!("INSERT OR IGNORE INTO live_apart (channel_a, channel_b) VALUES (?1, ?2)", a, b)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        drop(held);
        self.rebuild().await?;
        Ok(Apart { a, b })
    }

    /// Lets a refresh decide a channel's feeds again: what was merged,
    /// split or kept apart by hand is let go.
    pub async fn release(&self, channel: Uuid) -> Result<(), LiveError> {
        let held = self.0.building.lock().await;
        let mut tx = self.0.db.write().await?;
        let done = sqlx::query!("UPDATE live_feeds SET pinned = ?2 WHERE channel_id = ?1", channel, PIN_NONE)
            .execute(&mut *tx)
            .await?;
        sqlx::query!("DELETE FROM live_apart WHERE channel_a = ?1 OR channel_b = ?1", channel)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        drop(held);
        if done.rows_affected() == 0 {
            return Err(LiveError::NotFound("channel"));
        }
        self.rebuild().await
    }

    /// Every group, in Group order.
    pub async fn groups(&self) -> Result<Vec<GroupEdit>, LiveError> {
        let db = self.0.db.read();
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", name, region, renamed, hidden, is_new, start_here, admin_position, channels
               FROM live_groups ORDER BY rank"#
        )
        .fetch_all(db)
        .await?;
        let sources = sqlx::query!(
            r#"SELECT DISTINCT group_id AS "group: Uuid", provider AS "provider: Uuid" FROM live_group_sources"#
        )
        .fetch_all(db)
        .await?;
        let mut providers: BTreeMap<Uuid, Vec<Uuid>> = BTreeMap::new();
        for s in sources {
            providers.entry(s.group).or_default().push(s.provider);
        }
        Ok(rows
            .into_iter()
            .map(|g| GroupEdit {
                providers: providers.remove(&g.id).unwrap_or_default(),
                id: g.id,
                name: g.name,
                region: g.region,
                renamed: g.renamed != 0,
                hidden: g.hidden != 0,
                is_new: g.is_new != 0,
                start_here: g.start_here != 0,
                admin_position: g.admin_position,
                channels: g.channels,
            })
            .collect())
    }

    pub async fn change_group(&self, id: Uuid, change: GroupChange) -> Result<GroupEdit, LiveError> {
        let name = change.name.as_deref().map(|n| clean_text(n, "name")).transpose()?;
        if name.as_ref().is_some_and(Option::is_none) {
            return Err(invalid("name", "liveTv.invalid.emptyName"));
        }
        if change.start_here == Some(true) {
            let picked = sqlx::query_scalar!(
                r#"SELECT COUNT(*) AS "n!: i64" FROM live_groups WHERE start_here = 1 AND id != ?1"#,
                id
            )
            .fetch_one(self.0.db.read())
            .await?;
            if usize::try_from(picked).unwrap_or(usize::MAX) >= PINS_AT_MOST {
                return Err(invalid("start_here", "liveTv.invalid.tooManyPins"));
            }
        }
        let name = name.flatten();
        let hidden = change.hidden.map(i64::from);
        let start = change.start_here.map(i64::from);
        let mut tx = self.0.db.write().await?;
        let done = sqlx::query!(
            "UPDATE live_groups SET
                 name = COALESCE(?2, name), renamed = CASE WHEN ?2 IS NULL THEN renamed ELSE 1 END,
                 hidden = COALESCE(?3, hidden), start_here = COALESCE(?4, start_here),
                 is_new = CASE WHEN ?5 OR ?3 IS NOT NULL THEN 0 ELSE is_new END
             WHERE id = ?1",
            id,
            name,
            hidden,
            start,
            change.seen
        )
        .execute(&mut *tx)
        .await?;
        if hidden.is_some() {
            // Shown or hidden by hand, for every provider's feeds in it.
            sqlx::query!("UPDATE live_group_sources SET left_out = 0 WHERE group_id = ?1", id)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        if done.rows_affected() == 0 {
            return Err(LiveError::NotFound("group"));
        }
        self.rebuild().await?;
        self.groups().await?.into_iter().find(|g| g.id == id).ok_or(LiveError::NotFound("group"))
    }

    /// Hides, shows or marks seen many groups at once: a region's Show all,
    /// a large lineup's new groups looked over. One rebuild for them all.
    /// Ids no longer there are passed over; a group hidden isn't one to
    /// start on any more.
    pub async fn change_groups(&self, ids: &[Uuid], hidden: Option<bool>, seen: bool) -> Result<(), LiveError> {
        if ids.len() > GROUPS_AT_ONCE {
            return Err(invalid("ids", "liveTv.invalid.tooManyGroups"));
        }
        if hidden.is_none() && !seen {
            return Ok(());
        }
        let name: Option<String> = None;
        // A group hidden is no longer one to start on.
        let start: Option<i64> = (hidden == Some(true)).then_some(0);
        let hidden = hidden.map(i64::from);
        let mut tx = self.0.db.write().await?;
        for id in ids {
            sqlx::query!(
                "UPDATE live_groups SET
                 name = COALESCE(?2, name), renamed = CASE WHEN ?2 IS NULL THEN renamed ELSE 1 END,
                 hidden = COALESCE(?3, hidden), start_here = COALESCE(?4, start_here),
                 is_new = CASE WHEN ?5 OR ?3 IS NOT NULL THEN 0 ELSE is_new END
             WHERE id = ?1",
                id,
                name,
                hidden,
                start,
                seen
            )
            .execute(&mut *tx)
            .await?;
            if hidden.is_some() {
                sqlx::query!("UPDATE live_group_sources SET left_out = 0 WHERE group_id = ?1", id)
                    .execute(&mut *tx)
                    .await?;
            }
        }
        tx.commit().await?;
        self.rebuild().await
    }

    /// Merges `groups` into the first, which takes the place of the first
    /// of them in Group order.
    pub async fn merge_groups(&self, groups: &[Uuid]) -> Result<GroupEdit, LiveError> {
        let Some((&into, others)) = groups.split_first() else {
            return Err(invalid("groups", "liveTv.invalid.mergeTwo"));
        };
        if others.is_empty() || others.contains(&into) {
            return Err(invalid("groups", "liveTv.invalid.mergeTwo"));
        }
        for id in groups {
            self.group_exists(*id).await.map_err(|_| LiveError::NotFound("group"))?;
        }
        let mut tx = self.0.db.write().await?;
        for id in others {
            // Merged by hand: what the group it's merged into shows applies,
            // and what its provider chose there, if it still lists that
            // group; what the provider chose to bring in stays in.
            sqlx::query!(
                "UPDATE live_group_sources SET group_id = ?2, left_out = CASE WHEN left_out = 0 THEN 0 ELSE COALESCE(
                     (SELECT MIN(t.left_out) FROM live_group_sources t
                      WHERE t.provider = live_group_sources.provider AND t.group_id = ?2
                        AND t.missing_since IS NULL), 0) END
                 WHERE group_id = ?1",
                id,
                into
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("UPDATE live_channels SET set_group = ?2 WHERE set_group = ?1", id, into)
                .execute(&mut *tx)
                .await?;
            sqlx::query!(
                "INSERT OR IGNORE INTO live_pins (profile_id, group_id, position)
                 SELECT profile_id, ?2, position FROM live_pins WHERE group_id = ?1",
                id,
                into
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!(
                "UPDATE live_groups SET admin_position = (
                     SELECT MIN(admin_position) FROM live_groups WHERE id IN (?1, ?2))
                 WHERE id = ?2",
                id,
                into
            )
            .execute(&mut *tx)
            .await?;
            sqlx::query!("DELETE FROM live_groups WHERE id = ?1", id).execute(&mut *tx).await?;
        }
        tx.commit().await?;
        self.rebuild().await?;
        self.groups().await?.into_iter().find(|g| g.id == into).ok_or(LiveError::NotFound("group"))
    }

    /// The administrators' Group order: `order` first, the rest as the
    /// providers have them.
    pub async fn order_groups(&self, order: &[Uuid]) -> Result<(), LiveError> {
        let mut tx = self.0.db.write().await?;
        sqlx::query!("UPDATE live_groups SET admin_position = NULL").execute(&mut *tx).await?;
        let mut seen = Vec::new();
        for id in order {
            if seen.contains(id) {
                continue;
            }
            seen.push(*id);
            let position = i64::try_from(seen.len()).unwrap_or(i64::MAX);
            sqlx::query!("UPDATE live_groups SET admin_position = ?2 WHERE id = ?1", id, position)
                .execute(&mut *tx)
                .await?;
        }
        tx.commit().await?;
        self.rebuild().await
    }

    /// A provider's regions and groups to choose from, with what the choice
    /// starts with for a server in `country`.
    pub async fn choice(&self, provider: Uuid, country: Option<&str>) -> Result<Vec<ChoiceRegion>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT g.id AS "id: Uuid", g.name, g.region, g.hidden, s.left_out,
                      (SELECT COUNT(*) FROM live_feeds f WHERE f.provider = s.provider
                           AND f.source_group = s.source_name AND f.divider = 0 AND f.missing_since IS NULL)
                          AS "channels!: i64"
               FROM live_group_sources s JOIN live_groups g ON g.id = s.group_id
               WHERE s.provider = ?1 AND s.missing_since IS NULL ORDER BY s.position"#,
            provider
        )
        .fetch_all(self.0.db.read())
        .await?;
        if rows.is_empty() && self.provider(provider).await.is_err() {
            return Err(LiveError::NotFound("provider"));
        }
        let country = country.map(one_region);
        let mut regions: Vec<ChoiceRegion> = Vec::new();
        // Where each is among them, however it's written.
        let mut places: HashMap<Option<String>, usize> = HashMap::new();
        for row in rows {
            let place = row.region.as_deref().map(region_row);
            let here = country.is_some() && place == country;
            let suggested = here && !left_out_at_first(&row.name);
            let group = ChoiceGroup {
                id: row.id,
                name: row.name,
                region: row.region.clone(),
                channels: row.channels,
                chosen: row.hidden == 0 && row.left_out == 0,
                suggested,
            };
            let at = *places.entry(place).or_insert_with(|| {
                regions.push(ChoiceRegion { region: row.region.clone(), channels: 0, groups: Vec::new() });
                regions.len() - 1
            });
            if let (Some(shown), Some(also)) = (&mut regions[at].region, row.region)
                && (also.len(), &also) < (shown.len(), &*shown)
            {
                *shown = also;
            }
            let groups = &mut regions[at].groups;
            if let Some(same) = groups.iter_mut().find(|g| g.id == group.id) {
                same.channels += group.channels;
            } else {
                groups.push(group);
            }
        }
        for region in &mut regions {
            region.channels = region.groups.iter().map(|g| g.channels).sum();
        }
        Ok(regions)
    }

    /// Brings in `groups` of a provider: those of its groups chosen are
    /// shown, the rest hidden and kept, and none is new any more. A group
    /// another provider lists too is left out for this provider only: it
    /// stays as it was for the other, and this provider's feeds in it
    /// aren't shown.
    pub async fn choose(&self, provider: Uuid, groups: &[Uuid]) -> Result<(), LiveError> {
        let own: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT DISTINCT group_id AS "id: Uuid" FROM live_group_sources WHERE provider = ?1"#,
            provider
        )
        .fetch_all(self.0.db.read())
        .await?;
        if own.is_empty() && self.provider(provider).await.is_err() {
            return Err(LiveError::NotFound("provider"));
        }
        if groups.iter().any(|g| !own.contains(g)) {
            return Err(invalid("groups", "liveTv.invalid.noSuchGroup"));
        }
        let shared: Vec<Uuid> = sqlx::query_scalar!(
            r#"SELECT DISTINCT a.group_id AS "id: Uuid" FROM live_group_sources a JOIN live_group_sources b
                   ON b.group_id = a.group_id AND b.provider != a.provider
               WHERE a.provider = ?1"#,
            provider
        )
        .fetch_all(self.0.db.read())
        .await?;
        let mut tx = self.0.db.write().await?;
        for group in &own {
            let hidden = match (groups.contains(group), shared.contains(group)) {
                (true, _) => Some(0),
                (false, false) => Some(1),
                (false, true) => None,
            };
            sqlx::query!(
                "UPDATE live_groups SET hidden = COALESCE(?2, hidden), is_new = 0 WHERE id = ?1",
                group,
                hidden
            )
            .execute(&mut *tx)
            .await?;
            let left_out = i64::from(hidden.is_none());
            sqlx::query!(
                "UPDATE live_group_sources SET left_out = ?3 WHERE provider = ?1 AND group_id = ?2",
                provider,
                group,
                left_out
            )
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query!("UPDATE live_providers SET choosing = 0 WHERE connection_id = ?1", provider)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        self.rebuild().await
    }
}
