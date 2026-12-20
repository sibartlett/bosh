//! What other apps read of recordings, beside the server's own routes:
//! each program's recording, for a guide's marks; the airing each rule
//! was made from; whether an airing is a movie, for the library a rule
//! records into; and the works the asker has recorded. The Jellyfin
//! API's timers are made from these (jellyfin.md#live-tv).

use std::collections::{HashMap, HashSet};

use uuid::Uuid;

use super::{Asker, RecordingState, RecordingView, Recordings, RuleKind};
use crate::LiveError;

/// A program's recording, scheduled, in conflict or under way.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProgramMark {
    pub recording: Uuid,
    /// The profile it's of.
    pub profile: Uuid,
    /// Its rule, and what the rule records; none once the rule is gone.
    pub rule: Option<(Uuid, RuleKind)>,
    pub state: RecordingState,
    /// It was moved here from another airing by a conflict.
    pub moved: bool,
}

/// The airing a rule was made from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RuleAiring {
    pub channel: Option<Uuid>,
    /// The channel's name while it's in the lineup.
    pub channel_name: Option<String>,
    /// In ms since 1970.
    pub start: Option<i64>,
    /// A series rule's: the guide's series id it records by, where the
    /// airing had one; else it records by its title.
    pub series_id: Option<String>,
}

/// The most finished recordings an app's list reads.
pub const FINISHED_AT_MOST: i64 = 10_000;
/// The most recordings an app's schedule reads: well past what a guide's
/// fortnight records, where the server's own answers list
/// [`super::LISTED_AT_MOST`].
pub const SCHEDULE_AT_MOST: i64 = 5_000;

/// A finished recording, as an app's list of them reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    pub id: Uuid,
    pub profile: Uuid,
    /// Its rule; none once the rule is gone.
    pub rule: Option<Uuid>,
    pub library: Uuid,
    pub channel: Uuid,
    /// The work its copy is of.
    pub work: Uuid,
    /// Its program's categories, as the guide had them.
    pub categories: Vec<String>,
}

impl Recordings {
    /// The schedule `asker` sees for an app, from `from` to `to` (ms since
    /// 1970), only rule `rule`'s and channel `channel`'s when given: as
    /// [`Recordings::schedule_of`], [`SCHEDULE_AT_MOST`] at most of those.
    pub async fn app_schedule(
        &self,
        asker: &Asker,
        (from, to): (i64, i64),
        rule: Option<Uuid>,
        channel: Option<Uuid>,
    ) -> Result<Vec<RecordingView>, LiveError> {
        if to <= from {
            return Err(crate::invalid("to", "liveTv.invalid.window"));
        }
        let ids = sqlx::query_scalar!(
            r#"SELECT id AS "id: Uuid" FROM live_recordings
               WHERE state IN ('scheduled', 'conflict', 'recording') AND stop > ?1 AND start < ?2
                 AND (?3 OR profile_id = ?4) AND (?5 IS NULL OR rule_id = ?5) AND (?6 IS NULL OR channel_id = ?6)
               ORDER BY start, id LIMIT ?7"#,
            from,
            to,
            asker.admin,
            asker.profile,
            rule,
            channel,
            SCHEDULE_AT_MOST
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        self.0.views(asker, &ids).await
    }

    /// Each rule's next recording that `asker` sees, from `from` to `to`
    /// (ms since 1970): the first by start, scheduled, in conflict or under
    /// way, as [`Recordings::app_schedule`] orders them; only rule `rule`'s
    /// when given. Found for every rule, however many recordings there
    /// are.
    pub async fn next_of_rules(
        &self,
        asker: &Asker,
        from: i64,
        to: i64,
        rule: Option<Uuid>,
    ) -> Result<HashMap<Uuid, RecordingView>, LiveError> {
        if to <= from {
            return Err(crate::invalid("to", "liveTv.invalid.window"));
        }
        let ids = sqlx::query_scalar!(
            r#"SELECT id AS "id!: Uuid" FROM (
                   SELECT id, ROW_NUMBER() OVER (PARTITION BY rule_id ORDER BY start, id) AS n
                   FROM live_recordings
                   WHERE state IN ('scheduled', 'conflict', 'recording') AND stop > ?1 AND start < ?2
                     AND rule_id IS NOT NULL AND (?3 OR profile_id = ?4) AND (?5 IS NULL OR rule_id = ?5))
               WHERE n = 1"#,
            from,
            to,
            asker.admin,
            asker.profile,
            rule
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        let views = self.0.views(asker, &ids).await?;
        Ok(views.into_iter().filter_map(|v| Some((v.rule?, v))).collect())
    }

    /// The recording of each program in `programs` (its channel and its
    /// start, in ms since 1970) that `asker` sees: scheduled, in conflict
    /// or under way. Where two profiles record it, an administrator's
    /// own comes first.
    pub async fn marks(
        &self,
        asker: &Asker,
        programs: &[(Uuid, i64)],
    ) -> Result<HashMap<(Uuid, i64), ProgramMark>, LiveError> {
        let (Some(from), Some(to)) = (programs.iter().map(|p| p.1).min(), programs.iter().map(|p| p.1).max()) else {
            return Ok(HashMap::new());
        };
        let wanted: HashSet<(Uuid, i64)> = programs.iter().copied().collect();
        let rows = sqlx::query!(
            r#"SELECT r.id AS "id: Uuid", r.rule_id AS "rule: Uuid", l.kind AS "kind?: String", r.state,
                      r.channel_id AS "channel: Uuid", r.program_start, r.profile_id AS "profile: Uuid",
                      r.moved_from
               FROM live_recordings r LEFT JOIN live_rules l ON l.id = r.rule_id
               WHERE r.state IN ('scheduled', 'conflict', 'recording')
                 AND r.program_start >= ?1 AND r.program_start <= ?2
                 AND (?3 OR r.profile_id = ?4)
               ORDER BY r.id"#,
            from,
            to,
            asker.admin,
            asker.profile
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        let mut out: HashMap<(Uuid, i64), (bool, ProgramMark)> = HashMap::new();
        for r in rows {
            let key = (r.channel, r.program_start);
            if !wanted.contains(&key) {
                continue;
            }
            let own = r.profile == asker.profile;
            if out.get(&key).is_some_and(|(was_own, _)| *was_own || !own) {
                continue;
            }
            let rule = r.rule.zip(r.kind.as_deref().map(RuleKind::parse));
            let mark = ProgramMark {
                recording: r.id,
                profile: r.profile,
                rule,
                state: RecordingState::parse(&r.state),
                moved: r.moved_from.is_some(),
            };
            out.insert(key, (own, mark));
        }
        Ok(out.into_iter().map(|(key, (_, mark))| (key, mark)).collect())
    }

    /// The airing each rule `asker` sees was made from, by rule.
    pub async fn rule_airings(&self, asker: &Asker) -> Result<HashMap<Uuid, RuleAiring>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT r.id AS "id: Uuid", r.channel_id AS "channel: Uuid", r.start, 
                      CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END AS "name?: String",
                      r.series_id
               FROM live_rules r LEFT JOIN live_channels c ON c.id = r.channel_id
               WHERE (?1 OR r.profile_id = ?2)"#,
            asker.admin,
            asker.profile
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| {
                let airing =
                    RuleAiring { channel: r.channel, channel_name: r.name, start: r.start, series_id: r.series_id };
                (r.id, airing)
            })
            .collect())
    }

    /// Whether the program at `start` on `channel` is a movie, as a rule
    /// reads it: it records into a movies library, else a shows library.
    /// `None` when the guide has no such program.
    pub async fn airing_is_movie(&self, channel: Uuid, start: i64) -> Result<Option<bool>, LiveError> {
        Ok(self.0.airing(channel, start).await?.map(|a| a.is_movie()))
    }

    /// Those of `works` that `asker` sees a finished recording of.
    pub async fn recorded_works(&self, asker: &Asker, works: &[Uuid]) -> Result<HashSet<Uuid>, LiveError> {
        if works.is_empty() {
            return Ok(HashSet::new());
        }
        let ids = catalog::ids_json(works);
        let found = sqlx::query_scalar!(
            r#"SELECT DISTINCT work_id AS "work!: Uuid" FROM live_recordings
               WHERE work_id IN (SELECT unhex(value) FROM json_each(?1)) AND state = 'recorded'
                 AND copy_id IS NOT NULL AND (?2 OR profile_id = ?3)"#,
            ids,
            asker.admin,
            asker.profile
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        Ok(found.into_iter().collect())
    }

    /// Of `rules`, those `asker` sees whose recording was taken off (a
    /// canceled one) with none still to come or under way: a one-program
    /// or movie rule that will record nothing more. One still stopping
    /// counts as taken off: it won't record more, and replacing its rule
    /// leaves its row to its task ([`Recordings::add_rule_replacing`]).
    pub async fn taken_off(&self, asker: &Asker, rules: &[Uuid]) -> Result<Vec<Uuid>, LiveError> {
        let ids = catalog::ids_json(rules);
        Ok(sqlx::query_scalar!(
            r#"SELECT l.id AS "id: Uuid" FROM live_rules l
               WHERE l.id IN (SELECT unhex(value) FROM json_each(?1)) AND (?2 OR l.profile_id = ?3)
                 AND EXISTS (SELECT 1 FROM live_recordings r WHERE r.rule_id = l.id AND r.state = 'canceled')
                 AND NOT EXISTS (SELECT 1 FROM live_recordings r WHERE r.rule_id = l.id
                                 AND r.state IN ('scheduled', 'conflict', 'recording'))
               ORDER BY l.id"#,
            ids,
            asker.admin,
            asker.profile
        )
        .fetch_all(self.0.live.0.db.read())
        .await?)
    }

    /// Whether rule `id` records one program or movie and has nothing left
    /// to record: asked for again, from another airing, it takes that up
    /// ([`Recordings::add_rule_replacing`], whose pick-up asks the same).
    pub async fn spent(&self, id: Uuid) -> Result<bool, LiveError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT 1 AS "one!: i64" FROM live_rules l
               WHERE l.id = ?1 AND l.kind IN ('program', 'movie')
                 AND NOT EXISTS (SELECT 1 FROM live_recordings r WHERE r.rule_id = l.id
                                 AND r.state IN ('scheduled', 'conflict', 'recording'))"#,
            id
        )
        .fetch_optional(self.0.live.0.db.read())
        .await?
        .is_some())
    }

    /// The categories of recordings `ids` that `asker` sees, as the guide
    /// had their programs', by recording.
    pub async fn categories(&self, asker: &Asker, ids: &[Uuid]) -> Result<HashMap<Uuid, Vec<String>>, LiveError> {
        if ids.is_empty() {
            return Ok(HashMap::new());
        }
        let ids = catalog::ids_json(ids);
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", categories FROM live_recordings
               WHERE id IN (SELECT unhex(value) FROM json_each(?1)) AND (?2 OR profile_id = ?3)"#,
            ids,
            asker.admin,
            asker.profile
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        Ok(rows.into_iter().map(|r| (r.id, serde_json::from_str(&r.categories).unwrap_or_default())).collect())
    }

    /// The finished recordings of `work` that `asker` sees.
    pub async fn recordings_of_work(&self, asker: &Asker, work: Uuid) -> Result<Vec<Uuid>, LiveError> {
        Ok(sqlx::query_scalar!(
            r#"SELECT id AS "id: Uuid" FROM live_recordings
               WHERE work_id = ?1 AND state = 'recorded' AND copy_id IS NOT NULL AND (?2 OR profile_id = ?3)
               ORDER BY id"#,
            work,
            asker.admin,
            asker.profile
        )
        .fetch_all(self.0.live.0.db.read())
        .await?)
    }

    /// The finished recordings `asker` sees that are still copies of
    /// their works, the latest first, [`FINISHED_AT_MOST`] at most.
    pub async fn finished(&self, asker: &Asker) -> Result<Vec<Finished>, LiveError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", profile_id AS "profile: Uuid", rule_id AS "rule: Uuid",
                      library_id AS "library: Uuid", channel_id AS "channel: Uuid", work_id AS "work!: Uuid",
                      categories
               FROM live_recordings
               WHERE state = 'recorded' AND copy_id IS NOT NULL AND work_id IS NOT NULL AND (?1 OR profile_id = ?2)
               ORDER BY start DESC, id LIMIT ?3"#,
            asker.admin,
            asker.profile,
            FINISHED_AT_MOST
        )
        .fetch_all(self.0.live.0.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Finished {
                id: r.id,
                profile: r.profile,
                rule: r.rule,
                library: r.library,
                channel: r.channel,
                work: r.work,
                categories: serde_json::from_str(&r.categories).unwrap_or_default(),
            })
            .collect())
    }
}
