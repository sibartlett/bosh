//! What a profile sees of Live TV (live.md#a-large-lineup): its groups in
//! Group order, its channels a page at a time, the guide by a window of
//! rows and of time, where it starts, and its favorites, pins and Recently
//! watched. Only shown channels in groups its limits let it see are ever
//! read: hidden means not sent.

use std::collections::HashMap;

use futures_util::TryStreamExt;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use uuid::Uuid;

use crate::{GUIDE_ROWS_AT_MOST, Live, LiveError, PAGE_AT_MOST, PINS_AT_MOST, RECENT_FOR, invalid};

/// A day, in milliseconds: the home's plays are counted a day at a time.
const DAY_MS: i64 = 86_400_000;

/// Who's looking, and the groups its limits let it see (`None`: every
/// group). Whether it may watch Live TV at all is asked before.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seeing {
    pub profile: Uuid,
    pub groups: Option<Vec<Uuid>>,
}

impl Seeing {
    /// The groups as JSON ([`catalog::ids_json`]); `None` for every group.
    pub(crate) fn groups_json(&self) -> Option<String> {
        self.groups.as_ref().map(catalog::ids_json)
    }

    pub(crate) fn sees(&self, group: Option<Uuid>) -> bool {
        match (&self.groups, group) {
            (None, _) => true,
            (Some(groups), Some(group)) => groups.contains(&group),
            (Some(_), None) => false,
        }
    }
}

/// Which channels a list or the guide shows.
#[derive(Debug, Clone, Default, Deserialize, ToSchema)]
pub struct Filter {
    /// One group's.
    pub group: Option<Uuid>,
    /// The profile's Favorites.
    #[serde(default)]
    pub favorites: bool,
    /// Its Recently watched, most recent first.
    #[serde(default)]
    pub recent: bool,
    /// The channels watched most in the home this week, most first: those
    /// watched at all.
    #[serde(default)]
    pub watched_most: bool,
    /// Channels whose name holds this, or whose number it is.
    pub q: Option<String>,
    /// Only this channel: the player reads its own row by id.
    pub channel: Option<Uuid>,
}

/// A channel, as a profile sees it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChannelView {
    pub id: Uuid,
    /// Its name as people see it: cleaned of the region its provider
    /// prefixed ("CA| A&E HD" is "A&E HD"), or as an administrator named it.
    pub name: String,
    /// The region cleaned off its name ("CA"); null when there was none, or
    /// an administrator renamed it.
    pub region: Option<String>,
    /// Another shown channel has its name from another region ("BBC 1 HD"
    /// from UK and from CA): show `region` beside the name, except under a
    /// heading of that region.
    pub twin: bool,
    pub number: Option<String>,
    /// Its group; null for a provider's channels without one.
    pub group: Option<Uuid>,
    /// Its best feed's: `sd`, `hd`, `fhd`, `uhd`.
    pub quality: Option<String>,
    /// Whether it has a logo, at `/live/channels/{id}/logo`.
    pub logo: bool,
    /// The plate its logo sits on, read from the logo's edge once it's been
    /// fetched; null until then.
    pub logo_plate: Option<LogoPlate>,
    pub favorite: bool,
    /// Every feed of it missing or offline.
    pub offline: bool,
}

/// The plate a channel's logo sits on (live.md#logos), by the logo's
/// outer edge: `dark` (the theme's night surface) for a white or light
/// logo, `light` for dark ink, `panel` (the theme's panel) for colors or a
/// logo boxed in its own, `mid` (gray) for one edged in white and black.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum LogoPlate {
    Dark,
    Light,
    Panel,
    Mid,
}

impl LogoPlate {
    /// As the database keeps it; `None` for none, or a name it doesn't know.
    pub fn named(name: Option<&str>) -> Option<Self> {
        Some(match metadata::plate::Plate::named(name?)? {
            metadata::plate::Plate::Dark => Self::Dark,
            metadata::plate::Plate::Light => Self::Light,
            metadata::plate::Plate::Panel => Self::Panel,
            metadata::plate::Plate::Mid => Self::Mid,
        })
    }
}

/// A page of channels.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ChannelPage {
    pub items: Vec<ChannelView>,
    /// The next page's cursor; null at the end.
    pub next: Option<String>,
    /// The channels in the view, all told.
    pub total: i64,
}

/// A group, as a profile sees it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GroupView {
    pub id: Uuid,
    /// Its name; empty for channels a provider put in no group.
    pub name: String,
    /// The region its provider's name gave it ("UK").
    pub region: Option<String>,
    /// Its channels the profile sees.
    pub channels: i64,
    pub pinned: bool,
    /// One the administrators picked to start on.
    pub start_here: bool,
}

/// The profile's groups in Group order, with its Favorites and Recently
/// watched first.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Groups {
    pub favorites: i64,
    pub recent: i64,
    pub items: Vec<GroupView>,
}

/// Where a profile's guide and channel list open.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct Start {
    pub favorites: bool,
    pub recent: bool,
    /// Its pinned groups, or until it pins any, those the administrators
    /// picked to start on.
    pub groups: Vec<Uuid>,
    /// Whether `groups` are its own pins.
    pub pinned: bool,
}

/// A program in the guide.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct ProgramView {
    pub start: i64,
    pub stop: i64,
    pub title: String,
    pub subtitle: Option<String>,
    pub description: Option<String>,
    pub categories: Vec<String>,
    pub season: Option<i64>,
    pub episode: Option<i64>,
    pub year: Option<i64>,
    pub new: bool,
    pub live: bool,
    pub rating: Option<String>,
    /// Whether it's a movie, as recording rules count one: by its
    /// categories, or a Schedules Direct movie's id.
    pub movie: bool,
    /// The catalog's work it's of (an episode or a movie), where matching
    /// found one: its artwork and summary are the work's.
    pub work: Option<Uuid>,
}

/// A row of the guide: a channel and its programs in the window.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GuideRow {
    pub channel: ChannelView,
    pub programs: Vec<ProgramView>,
}

/// A window of the guide's rows.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GuidePage {
    pub rows: Vec<GuideRow>,
    pub next: Option<String>,
    pub total: i64,
}

fn offset_of(cursor: Option<&str>) -> Result<i64, LiveError> {
    match cursor {
        None => Ok(0),
        Some(cursor) => {
            cursor.parse::<i64>().ok().filter(|n| *n >= 0).ok_or(invalid("cursor", "liveTv.invalid.cursor"))
        }
    }
}

/// A search as `LIKE` reads it, and as a number.
pub(crate) fn search_of(q: Option<&str>) -> (Option<String>, Option<String>) {
    let Some(q) = q.map(str::trim).filter(|q| !q.is_empty()) else { return (None, None) };
    let q: String = q.chars().take(100).collect();
    let escaped = q.replace('\\', "\\\\").replace('%', "\\%").replace('_', "\\_");
    (Some(format!("%{}%", catalog::alike(&escaped))), Some(q))
}

struct ChannelQuery<'a> {
    profile: Uuid,
    groups: Option<String>,
    filter: &'a Filter,
    like: Option<String>,
    number: Option<String>,
    since: i64,
    week: i64,
}

// Keep the page, its count and a jump on the same filters and sort keys.
// SQLx checks each complete statement after joining the two literals.
macro_rules! channel_query {
    ($view:ident, $select:literal $(, $arg:expr)*) => {
        sqlx::query!(
            r#"WITH visible AS (
               SELECT c.*, CASE WHEN ?5 = 1 THEN
                            -(SELECT r.watched FROM live_recent r WHERE r.profile_id = ?1 AND r.channel_id = c.id)
                        WHEN ?9 = 1 THEN
                            -(SELECT SUM(p.plays) FROM live_plays p WHERE p.channel_id = c.id AND p.day > ?10)
                        ELSE c.rank END AS priority
               FROM live_channels c
               WHERE c.shown = 1
                 AND (?2 IS NULL OR c.group_id IN (SELECT unhex(value) FROM json_each(?2)))
                 AND (?3 IS NULL OR c.group_id = ?3)
                 AND (?4 = 0 OR c.id IN (SELECT channel_id FROM live_favorites WHERE profile_id = ?1))
                 AND (?5 = 0 OR c.id IN (SELECT channel_id FROM live_recent WHERE profile_id = ?1 AND watched > ?6))
                 AND (?7 IS NULL OR c.search_name LIKE ?7 ESCAPE '\' OR c.number = ?8)
                 AND (?9 = 0 OR c.id IN (SELECT channel_id FROM live_plays WHERE day > ?10))
                 AND (?11 IS NULL OR c.id = ?11)
            ) "# + $select,
            $view.profile,
            $view.groups,
            $view.filter.group,
            $view.filter.favorites,
            $view.filter.recent,
            $view.since,
            $view.like,
            $view.number,
            $view.filter.watched_most,
            $view.week,
            $view.filter.channel
            $(, $arg)*
        )
    };
}

impl Live {
    fn channel_view<'a>(&self, seeing: &Seeing, filter: &'a Filter) -> ChannelQuery<'a> {
        let (like, number) = search_of(filter.q.as_deref());
        let since = self.now() - RECENT_FOR;
        ChannelQuery {
            profile: seeing.profile,
            groups: seeing.groups_json(),
            filter,
            like,
            number,
            since,
            week: since.div_euclid(DAY_MS),
        }
    }

    /// The groups `seeing` sees, in Group order.
    pub async fn groups_for(&self, seeing: &Seeing) -> Result<Groups, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT g.id AS "id: Uuid", g.name, g.region, g.channels, g.start_here,
                      EXISTS (SELECT 1 FROM live_pins p WHERE p.profile_id = ?1 AND p.group_id = g.id) AS "pinned!: bool"
               FROM live_groups g WHERE g.hidden = 0 AND g.channels > 0 ORDER BY g.rank"#,
            seeing.profile
        )
        .fetch_all(self.0.db.read())
        .await?;
        let items = rows
            .into_iter()
            .filter(|g| seeing.sees(Some(g.id)))
            .map(|g| GroupView {
                id: g.id,
                name: g.name,
                region: g.region,
                channels: g.channels,
                pinned: g.pinned,
                start_here: g.start_here != 0,
            })
            .collect();
        let favorites =
            self.channels_for(seeing, &Filter { favorites: true, ..Filter::default() }, None, 1).await?.total;
        let recent = self.channels_for(seeing, &Filter { recent: true, ..Filter::default() }, None, 1).await?.total;
        Ok(Groups { favorites, recent, items })
    }

    /// A page of the channels `seeing` sees, by `filter`, from `cursor`.
    pub async fn channels_for(
        &self,
        seeing: &Seeing,
        filter: &Filter,
        cursor: Option<&str>,
        limit: u32,
    ) -> Result<ChannelPage, LiveError> {
        let offset = offset_of(cursor)?;
        let limit = i64::from(limit.clamp(1, PAGE_AT_MOST));
        let view = self.channel_view(seeing, filter);
        let rows = channel_query!(
            view,
            r#"SELECT c.id AS "id: Uuid", c.name, c.region, c.twin, c.number, c.group_id AS "group_id: Uuid",
                      c.quality, c.logo_url IS NOT NULL AS "logo!: bool", c.logo_plate, c.offline,
                      EXISTS (SELECT 1 FROM live_favorites f WHERE f.profile_id = ?1 AND f.channel_id = c.id)
                          AS "favorite!: bool"
               FROM visible c ORDER BY c.priority, c.rank LIMIT ?12 OFFSET ?13"#,
            limit,
            offset
        )
        .fetch_all(self.0.db.read())
        .await?;
        // A player's first page by id already contains every match.
        let total = if filter.channel.is_some() && offset == 0 {
            i64::from(!rows.is_empty())
        } else {
            channel_query!(view, r#"SELECT COUNT(*) AS "total!: i64" FROM visible"#)
                .fetch_one(self.0.db.read())
                .await?
                .total
        };
        let items: Vec<ChannelView> = rows
            .into_iter()
            .map(|c| ChannelView {
                id: c.id,
                name: c.name,
                region: c.region,
                twin: c.twin != 0,
                number: c.number,
                group: c.group_id,
                quality: c.quality,
                logo: c.logo,
                logo_plate: LogoPlate::named(c.logo_plate.as_deref()),
                favorite: c.favorite,
                offline: c.offline != 0,
            })
            .collect();
        let read = offset + i64::try_from(items.len()).unwrap_or(0);
        let next = (read < total && !items.is_empty()).then(|| read.to_string());
        Ok(ChannelPage { items, next, total })
    }

    /// Where the channel numbered `number` is in the view: its place, for
    /// jumping to it.
    pub async fn place_of(&self, seeing: &Seeing, filter: &Filter, number: &str) -> Result<Option<i64>, LiveError> {
        let view = self.channel_view(seeing, filter);
        // Match only after numbering the view. Two channels can have the same number.
        let row = channel_query!(
            view,
            r#"SELECT place AS "place!: i64" FROM (
                   SELECT number, ROW_NUMBER() OVER (ORDER BY priority, rank) - 1 AS place
                   FROM visible ORDER BY priority, rank
               ) WHERE number = ?12 LIMIT 1"#,
            number.trim()
        )
        .fetch_optional(self.0.db.read())
        .await?;
        Ok(row.map(|r| r.place))
    }

    /// The channel after `channel` (`forward`) or before it in the order
    /// `seeing` sees every channel in, round at the ends, as a remote's
    /// channel up and down go (casting.md#live-tv). `None` when it sees
    /// no channel; the first when it doesn't see `channel`.
    pub async fn step_from(&self, seeing: &Seeing, channel: Uuid, forward: bool) -> Result<Option<Uuid>, LiveError> {
        let all = Filter::default();
        let mut cursor: Option<String> = None;
        let (mut first, mut last) = (None, None);
        let mut found = false;
        loop {
            let page = self.channels_for(seeing, &all, cursor.as_deref(), PAGE_AT_MOST).await?;
            for item in &page.items {
                first.get_or_insert(item.id);
                if found && forward {
                    return Ok(Some(item.id));
                }
                if item.id == channel {
                    if !forward && last.is_some() {
                        return Ok(last);
                    }
                    found = true;
                }
                last = Some(item.id);
            }
            match page.next {
                Some(next) => cursor = Some(next),
                None => break,
            }
        }
        // Past the last, round to the first; before the first, round to the
        // last; not seen, the first.
        Ok(if found && !forward { last } else { first })
    }

    /// A window of the guide: up to 100 rows from `cursor`, with their
    /// programs between `from` and `to` (at most three days).
    pub async fn guide_for(
        &self,
        seeing: &Seeing,
        filter: &Filter,
        cursor: Option<&str>,
        limit: u32,
        from: i64,
        to: i64,
    ) -> Result<GuidePage, LiveError> {
        if to <= from || to.checked_sub(from).is_none_or(|window| window > 3 * 86_400_000) {
            return Err(invalid("to", "liveTv.invalid.window"));
        }
        let page = self.channels_for(seeing, filter, cursor, limit.min(GUIDE_ROWS_AT_MOST)).await?;
        let mut rows: Vec<_> =
            page.items.into_iter().map(|channel| GuideRow { channel, programs: Vec::new() }).collect();
        if !rows.is_empty() {
            self.fill_programs(&mut rows, from, to).await?;
        }
        Ok(GuidePage { rows, next: page.next, total: page.total })
    }

    async fn fill_programs(&self, rows: &mut [GuideRow], from: i64, to: i64) -> Result<(), LiveError> {
        let ids = catalog::ids_json(rows.iter().map(|r| &r.channel.id));
        let mut programs: HashMap<_, _> = rows.iter_mut().map(|r| (r.channel.id, &mut r.programs)).collect();
        // The primary key orders starts within each guide channel. Stop before
        // the 501st match, so even a crowded window reads at most 500 into Rust.
        let mut stream = sqlx::query!(
            r#"SELECT c.id AS "id: Uuid", p.start, p.stop, p.title, p.subtitle, p.description, p.categories,
                      p.season, p.episode, p.year, p.new, p.live, p.rating, p.episode_id, p.work_id AS "work: Uuid"
               FROM live_channels c CROSS JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id IN (SELECT unhex(value) FROM json_each(?1)) AND p.stop > ?2
                 AND p.start < COALESCE((
                     SELECT cut.start FROM live_programs cut
                     WHERE cut.guide = c.guide AND cut.channel = c.guide_channel
                       AND cut.stop > ?2 AND cut.start < ?3
                     ORDER BY cut.start LIMIT 1 OFFSET 500
                 ), ?3)
               ORDER BY c.id, p.start"#,
            ids,
            from,
            to
        )
        .fetch(self.0.db.read());
        while let Some(p) = stream.try_next().await? {
            let Some(row) = programs.get_mut(&p.id) else { continue };
            let categories: Vec<String> = serde_json::from_str(&p.categories).unwrap_or_default();
            row.push(ProgramView {
                movie: crate::recordings::programs::is_movie(p.episode_id.as_deref(), &categories),
                start: p.start,
                stop: p.stop,
                title: p.title,
                subtitle: p.subtitle,
                description: p.description,
                categories,
                season: p.season,
                episode: p.episode,
                year: p.year,
                new: p.new != 0,
                live: p.live != 0,
                rating: p.rating,
                work: p.work,
            });
        }
        Ok(())
    }

    /// Where `seeing`'s guide and channel list open.
    pub async fn start_for(&self, seeing: &Seeing) -> Result<Start, LiveError> {
        let groups = self.groups_for(seeing).await?;
        // The profile's pins in the order it chose, of the groups it sees.
        let order = sqlx::query_scalar!(
            r#"SELECT group_id AS "id: Uuid" FROM live_pins WHERE profile_id = ?1 ORDER BY position"#,
            seeing.profile
        )
        .fetch_all(self.0.db.read())
        .await?;
        let pinned: Vec<Uuid> = order
            .into_iter()
            .filter(|id| groups.items.iter().any(|g| g.pinned && g.id == *id))
            .take(PINS_AT_MOST)
            .collect();
        let (groups_out, own) = if pinned.is_empty() {
            (groups.items.iter().filter(|g| g.start_here).map(|g| g.id).take(PINS_AT_MOST).collect(), false)
        } else {
            (pinned, true)
        };
        Ok(Start { favorites: groups.favorites > 0, recent: groups.recent > 0, groups: groups_out, pinned: own })
    }

    /// Whether `seeing` sees the channel `id`.
    pub async fn sees_channel(&self, seeing: &Seeing, id: Uuid) -> Result<bool, LiveError> {
        let row = sqlx::query!(r#"SELECT shown, group_id AS "group_id: Uuid" FROM live_channels WHERE id = ?1"#, id)
            .fetch_optional(self.0.db.read())
            .await?;
        Ok(row.is_some_and(|r| r.shown != 0 && seeing.sees(r.group_id)))
    }

    /// Whether what's said to a profile names the channel `id`: an
    /// administrator's sees them all, any other the ones `seeing` does.
    /// Nothing is named where that can't be read (`None`).
    pub async fn names_channel(&self, admin: bool, seeing: Option<&Seeing>, id: Uuid) -> bool {
        if admin {
            return true;
        }
        let Some(seeing) = seeing else { return false };
        self.sees_channel(seeing, id).await.unwrap_or_else(|err| {
            tracing::error!("whether a profile sees a channel can't be read: {err}");
            false
        })
    }

    /// Stars or unstars a channel `seeing` sees.
    pub async fn set_favorite(&self, seeing: &Seeing, channel: Uuid, favorite: bool) -> Result<(), LiveError> {
        if favorite && !self.sees_channel(seeing, channel).await? {
            return Err(LiveError::NotFound("channel"));
        }
        let now = self.now();
        let mut tx = self.0.db.write().await?;
        if favorite {
            sqlx::query!(
                "INSERT INTO live_favorites (profile_id, channel_id, added) VALUES (?1, ?2, ?3)
                 ON CONFLICT DO NOTHING",
                seeing.profile,
                channel,
                now
            )
            .execute(&mut *tx)
            .await?;
        } else {
            sqlx::query!(
                "DELETE FROM live_favorites WHERE profile_id = ?1 AND channel_id = ?2",
                seeing.profile,
                channel
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(())
    }

    /// Pins `groups`, in order, in place of the profile's pins: at most 8,
    /// each one it sees.
    pub async fn set_pins(&self, seeing: &Seeing, groups: &[Uuid]) -> Result<Vec<Uuid>, LiveError> {
        let mut pins: Vec<Uuid> = Vec::new();
        for group in groups {
            if !pins.contains(group) {
                pins.push(*group);
            }
        }
        if pins.len() > PINS_AT_MOST {
            return Err(invalid("groups", "liveTv.invalid.tooManyPins"));
        }
        let visible = self.groups_for(seeing).await?;
        if pins.iter().any(|p| !visible.items.iter().any(|g| g.id == *p)) {
            return Err(invalid("groups", "liveTv.invalid.noSuchGroup"));
        }
        let mut tx = self.0.db.write().await?;
        sqlx::query!("DELETE FROM live_pins WHERE profile_id = ?1", seeing.profile).execute(&mut *tx).await?;
        for (position, group) in pins.iter().enumerate() {
            let position = i64::try_from(position).unwrap_or(0);
            sqlx::query!(
                "INSERT INTO live_pins (profile_id, group_id, position) VALUES (?1, ?2, ?3)",
                seeing.profile,
                group,
                position
            )
            .execute(&mut *tx)
            .await?;
        }
        tx.commit().await?;
        Ok(pins)
    }

    /// Counts a watch of `channel` over a minute for the home's Watched
    /// most: a day at a time, a week kept, not whose.
    pub async fn played(&self, channel: Uuid, feed: Option<(Uuid, &str)>) -> Result<(), LiveError> {
        let now = self.now();
        let (day, old_day) = (now.div_euclid(DAY_MS), (now - RECENT_FOR).div_euclid(DAY_MS));
        let (provider, feed_id) = feed.unzip();
        let mut tx = self.0.db.write().await?;
        // The channel the feed is in now, merged since or not; none once
        // the channel's gone.
        sqlx::query!(
            "INSERT INTO live_plays (channel_id, day, plays)
             SELECT id, ?2, 1 FROM live_channels
             WHERE id = IFNULL((SELECT channel_id FROM live_feeds WHERE provider = ?3 AND feed_id = ?4), ?1)
             ON CONFLICT (channel_id, day) DO UPDATE SET plays = plays + 1",
            channel,
            day,
            provider,
            feed_id
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!("DELETE FROM live_plays WHERE day < ?1", old_day).execute(&mut *tx).await?;
        tx.commit().await?;
        Ok(())
    }

    /// Remembers that `profile` watched `channel`, for Recently watched;
    /// those past a week are forgotten.
    pub async fn watched(&self, profile: Uuid, channel: Uuid) -> Result<(), LiveError> {
        let now = self.now();
        let gone = now - RECENT_FOR;
        let mut tx = self.0.db.write().await?;
        sqlx::query!(
            "INSERT INTO live_recent (profile_id, channel_id, watched) VALUES (?1, ?2, ?3)
             ON CONFLICT (profile_id, channel_id) DO UPDATE SET watched = excluded.watched",
            profile,
            channel,
            now
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!("DELETE FROM live_recent WHERE profile_id = ?1 AND watched < ?2", profile, gone)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::search_of;

    #[test]
    fn a_search_finds_turkish_capitals() {
        // As channels' search names are kept (catalog::alike): "türkiye"
        // finds "TÜRKİYE", and "IŞIK" finds "Işıklar".
        assert_eq!(search_of(Some(" TÜRKİYE ")).0.as_deref(), Some("%türkiye%"));
        assert_eq!(search_of(Some("IŞIK")).0, search_of(Some("ışık")).0);
        assert_eq!(search_of(Some("50%_off")).0.as_deref(), Some("%50\\%\\_off%"));
    }
}
