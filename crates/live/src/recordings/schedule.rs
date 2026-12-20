//! Working out the schedule: each rule's airings in the guide, what it
//! skips, who gets a connection ([`super::plan`]), and the recordings and
//! wants that follow, kept as they were where nothing changed.

use std::collections::{BTreeMap, HashMap, HashSet};

use catalog::NewWant;
use std::sync::{Arc, OnceLock, PoisonError};
use uuid::Uuid;

use super::plan::{self, Airing, Capacity, Placed, Wanted};
use super::programs::AiringRow;
use super::{Asker, ConflictInfo, Inner, Priority, PriorityPreview, RecordingState, RuleKind, Shortage};
use crate::LiveError;

/// A rule, as the schedule reads it.
struct RuleRow {
    id: Uuid,
    profile: Uuid,
    library: Uuid,
    kind: RuleKind,
    title: String,
    series_id: Option<String>,
    program_key: Option<String>,
    channel: Option<Uuid>,
    start: Option<i64>,
    only_channel: Option<Uuid>,
    before: i64,
    after: i64,
    priority: i64,
    created: i64,
}

/// A recording a rule wants, and its airings, the first tried first.
struct Candidate {
    rule: usize,
    key: String,
    airings: Vec<AiringRow>,
    /// Its recording already scheduled or under way, and its state.
    row: Option<(Uuid, RecordingState)>,
    work: Option<Uuid>,
}

/// A recording kept from the last working out.
struct Existing {
    id: Uuid,
    rule: Option<Uuid>,
    key: String,
    state: RecordingState,
    channel: Uuid,
    /// Its times, padding included.
    start: i64,
    stop: i64,
    library: Uuid,
    work: Option<Uuid>,
    want: Option<Uuid>,
    profile: Uuid,
    /// The recording it shares.
    shares: Option<Uuid>,
}

/// Keep just the scheduling inputs while conflicts exist. A preview is a
/// read-only pass over the same airings, including every episode of a rule.
pub(super) struct PreviewPlan {
    wanted: Vec<Wanted>,
    capacity: Capacity,
    placed: Vec<Placed>,
    entries: Vec<PreviewEntry>,
    raises: HashMap<Uuid, OnceLock<Impact>>,
}

struct PreviewEntry {
    id: Option<Uuid>,
    rule: Uuid,
    owner: Uuid,
    title: String,
}

struct Impact {
    resolved: HashSet<usize>,
    displaced: Vec<usize>,
}

impl PreviewPlan {
    fn raise(&self, rule: Uuid) -> Impact {
        let mut wanted = self.wanted.clone();
        for (w, entry) in wanted.iter_mut().zip(&self.entries) {
            if entry.rule == rule {
                w.priority += 1;
            }
        }
        let after = plan::place(&wanted, &self.capacity);
        let records = |p: &Placed| matches!(p, Placed::Records(_) | Placed::Shares(_));
        let mut result = Impact { resolved: HashSet::new(), displaced: Vec::new() };
        for (i, (old, new)) in self.placed.iter().zip(&after).enumerate().take(self.entries.len()) {
            if records(old) && !records(new) {
                result.displaced.push(i);
            }
            if self.entries[i].rule == rule && records(new) {
                result.resolved.insert(i);
            }
        }
        result
    }

    pub(super) fn preview(&self, asker: Asker, id: Uuid, rule: Option<Uuid>, start: i64) -> Option<PriorityPreview> {
        let rule = rule?;
        let index = self.entries.iter().position(|e| e.id == Some(id) && e.rule == rule && asker.sees(e.owner))?;
        let Placed::Conflict { airing, .. } = self.placed[index] else { return None };
        let target = &self.wanted[index];
        if target.airings[airing].start != start {
            return None;
        }
        let impact = self.raises.get(&rule)?.get_or_init(|| self.raise(rule));
        let mut preview = PriorityPreview {
            priority: Priority::of(i64::from(target.priority) + 1),
            records: impact.resolved.contains(&index),
            displaced: Vec::new(),
            anonymous: 0,
        };
        for &i in &impact.displaced {
            let entry = &self.entries[i];
            if asker.sees(entry.owner) {
                preview.displaced.push(entry.title.clone());
            } else {
                preview.anonymous += 1;
            }
        }
        Some(preview)
    }
}

impl Inner {
    /// The program at `start` on `channel`, if the guide has it there.
    pub(super) async fn airing(&self, channel: Uuid, start: i64) -> Result<Option<AiringRow>, crate::LiveError> {
        let row = sqlx::query!(
            r#"SELECT c.id AS "channel: Uuid", CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END
                          AS "channel_name!: String", c.group_id AS "group_id: Uuid",
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.series_id, p.episode_id, p.original_air_date, p.new, p.work_id AS "work: Uuid"
               FROM live_channels c JOIN live_programs p ON p.guide = c.guide AND p.channel = c.guide_channel
               WHERE c.id = ?1 AND p.start = ?2 AND c.shown = 1"#,
            channel,
            start
        )
        .fetch_optional(self.live.0.db.read())
        .await?;
        Ok(row.map(|r| AiringRow {
            channel: r.channel,
            channel_name: r.channel_name,
            group: r.group_id,
            start: r.start,
            stop: r.stop,
            title: r.title,
            subtitle: r.subtitle,
            description: r.description,
            categories: serde_json::from_str(&r.categories).unwrap_or_default(),
            season: r.season,
            episode: r.episode,
            year: r.year,
            series_id: r.series_id,
            episode_id: r.episode_id,
            original_air_date: r.original_air_date,
            new: r.new != 0,
            work: r.work,
        }))
    }

    /// Airings to come of programs titled `title`, or of series
    /// `series_id`, on the channels shown.
    async fn airings_of(
        &self,
        title: &str,
        series_id: Option<&str>,
        now: i64,
    ) -> Result<Vec<AiringRow>, crate::LiveError> {
        let rows = sqlx::query!(
            r#"SELECT c.id AS "channel: Uuid", CASE WHEN c.twin = 1 AND c.region IS NOT NULL THEN c.name || ' (' || c.region || ')' ELSE c.name END
                          AS "channel_name!: String", c.group_id AS "group_id: Uuid",
                      p.start, p.stop, p.title, p.subtitle, p.description, p.categories, p.season, p.episode,
                      p.year, p.series_id, p.episode_id, p.original_air_date, p.new, p.work_id AS "work: Uuid"
               FROM live_programs p JOIN live_channels c ON c.guide = p.guide AND c.guide_channel = p.channel
               WHERE (p.title = ?1 COLLATE NOCASE OR (?2 IS NOT NULL AND p.series_id = ?2))
                 AND p.stop > ?3 AND c.shown = 1
               ORDER BY p.start, c.rank
               LIMIT 5000"#,
            title,
            series_id,
            now
        )
        .fetch_all(self.live.0.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| AiringRow {
                channel: r.channel,
                channel_name: r.channel_name,
                group: r.group_id,
                start: r.start,
                stop: r.stop,
                title: r.title,
                subtitle: r.subtitle,
                description: r.description,
                categories: serde_json::from_str(&r.categories).unwrap_or_default(),
                season: r.season,
                episode: r.episode,
                year: r.year,
                series_id: r.series_id,
                episode_id: r.episode_id,
                original_air_date: r.original_air_date,
                new: r.new != 0,
                work: r.work,
            })
            .collect())
    }

    async fn rule_rows(&self) -> Result<Vec<RuleRow>, crate::LiveError> {
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", profile_id AS "profile: Uuid", library_id AS "library: Uuid", kind, title,
                      series_id, program_key, channel_id AS "channel: Uuid", start,
                      only_channel AS "only_channel: Uuid", padding_before, padding_after, priority, created
               FROM live_rules ORDER BY created, id"#
        )
        .fetch_all(self.live.0.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| RuleRow {
                id: r.id,
                profile: r.profile,
                library: r.library,
                kind: RuleKind::parse(&r.kind),
                title: r.title,
                series_id: r.series_id,
                program_key: r.program_key,
                channel: r.channel,
                start: r.start,
                only_channel: r.only_channel,
                before: r.padding_before,
                after: r.padding_after,
                priority: r.priority,
                created: r.created,
            })
            .collect())
    }

    /// The groups each profile sees; `None` for every group, none for a
    /// profile that doesn't record. A profile whose limits can't be read
    /// is left out: its rules and their recordings wait as they are.
    async fn groups_of(&self, profiles: &HashSet<Uuid>) -> HashMap<Uuid, Option<Vec<Uuid>>> {
        let mut out = HashMap::new();
        for &profile in profiles {
            let groups = match &self.seer {
                Some(seer) => match seer.effective(profile, false).await {
                    Ok(effective) if effective.live.record => effective.live.groups,
                    Ok(_) => Some(Vec::new()),
                    Err(err) => {
                        tracing::warn!(%profile, "a profile's limits can't be read, so its rules wait: {err}");
                        continue;
                    }
                },
                None => None,
            };
            out.insert(profile, groups);
        }
        out
    }

    /// Works the schedule out again: see the module's comment.
    pub(super) async fn plan(&self) -> Result<(), LiveError> {
        let _one = self.scheduling.lock().await;
        let now = self.live.now();
        let rules = self.rule_rows().await?;
        let profiles: HashSet<Uuid> = rules.iter().map(|r| r.profile).collect();
        let groups = self.groups_of(&profiles).await;

        // What's kept from before: recordings to come or under way, what
        // each rule recorded, deleted or had taken off, and what's been
        // recorded into each library (whoever's rule it was).
        let existing = self.existing(now).await?;
        let mut done: HashSet<(Uuid, String)> = HashSet::new();
        let mut done_works: HashSet<(Uuid, Uuid)> = HashSet::new();
        // What a rule finished before it took up another airing doesn't
        // count for it (`Recordings::add_rule_replacing`).
        let finished = sqlx::query!(
            r#"SELECT r.rule_id AS "rule: Uuid", r.library_id AS "library: Uuid", r.program_key,
                      r.work_id AS "work: Uuid", r.state, r.created < COALESCE(l.picked_up, 0) AS "before!: bool"
               FROM live_recordings r LEFT JOIN live_rules l ON l.id = r.rule_id
               WHERE r.state IN ('recorded', 'deleted', 'canceled') OR (r.state = 'recording' AND r.stop <= ?1)
                  OR (r.state = 'failed' AND r.program_stop > ?1)"#,
            now
        )
        .fetch_all(self.live.0.db.read())
        .await?;
        for f in finished {
            if let Some(rule) = f.rule
                && !f.before
            {
                done.insert((rule, f.program_key));
            }
            if let Some(work) = f.work
                && f.state == "recorded"
            {
                done_works.insert((f.library, work));
            }
        }

        let mut candidates: Vec<Candidate> = Vec::new();
        // Profiles whose limits couldn't be read: theirs stay as they are.
        let mut waiting: HashSet<Uuid> = HashSet::new();
        // A rule whose library went records nothing.
        let mut libraries: HashMap<Uuid, bool> = HashMap::new();
        for (index, rule) in rules.iter().enumerate() {
            let kept = match libraries.get(&rule.library) {
                Some(&kept) => kept,
                None => {
                    let kept = self.catalog.library(rule.library).await?.is_some();
                    libraries.insert(rule.library, kept);
                    kept
                }
            };
            if !kept {
                continue;
            }
            // The groups its profile sees: `None` for every group.
            let Some(seen) = groups.get(&rule.profile) else {
                waiting.insert(rule.profile);
                continue;
            };
            let seen: Option<&Vec<Uuid>> = seen.as_ref();
            let sees = |a: &AiringRow| seen.is_none_or(|g| a.group.is_some_and(|group| g.contains(&group)));
            let mut airings = self.airings_of(&rule.title, rule.series_id.as_deref(), now).await?;
            airings.retain(|a| {
                sees(a)
                    && rule.only_channel.is_none_or(|c| c == a.channel)
                    && match rule.kind {
                        RuleKind::Program | RuleKind::Movie => rule.program_key.as_deref() == Some(&a.program_key()),
                        RuleKind::Series | RuleKind::New => {
                            let series = super::programs::same_series(
                                rule.series_id.as_deref(),
                                &rule.title,
                                a.series_id.as_deref(),
                                &a.title,
                            );
                            series && !a.is_movie() && (rule.kind == RuleKind::Series || a.new)
                        }
                    }
            });
            // One recording a program, each with its airings.
            let mut by_key: BTreeMap<String, Vec<AiringRow>> = BTreeMap::new();
            for airing in airings {
                by_key.entry(airing.program_key()).or_default().push(airing);
            }
            for (key, mut airings) in by_key {
                let row = existing.iter().find(|e| e.rule == Some(rule.id) && e.key == key);
                if row.is_none() && done.contains(&(rule.id, key.clone())) {
                    continue;
                }
                let work = row.and_then(|r| r.work).or_else(|| airings.iter().find_map(|a| a.work));
                // A series or a movie skips what the library has: a file,
                // or a copy recorded before, even once it's scheduled.
                let waits = row.is_none_or(|r| r.state != RecordingState::Recording);
                if waits
                    && rule.kind != RuleKind::Program
                    && let Some(work) = work
                    && ((rule.kind != RuleKind::Movie && done_works.contains(&(rule.library, work)))
                        || self.catalog.has_copy_in(work, rule.library).await?)
                {
                    continue;
                }
                // The airing a rule was made from first, then by start.
                airings.sort_by_key(|a| (Some(a.channel) != rule.channel || Some(a.start) != rule.start, a.start));
                candidates.push(Candidate { rule: index, key, airings, row: row.map(|r| (r.id, r.state)), work });
            }
        }

        // New candidates get their recording and want now, so the work is
        // known to share.
        for candidate in &mut candidates {
            if candidate.row.is_some() {
                continue;
            }
            let rule = &rules[candidate.rule];
            let Some(first) = candidate.airings.first().cloned() else { continue };
            let id = self.live.0.context.new_id();
            self.insert_recording(id, rule, &candidate.key, &first, now).await?;
            let guess = first.guess(&self.live.0.context.zone());
            let new = NewWant {
                work: candidate.work,
                guess: &guess,
                summary: first.description.as_deref(),
                library: rule.library,
                reason: "recording",
                rule: Some(rule.id),
                by: Some(rule.profile),
                until: Some(first.stop + rule.after),
            };
            match self.catalog.want(&new).await {
                Ok(catalog::WantMade { work, want, .. }) => {
                    candidate.work = Some(work);
                    let mut tx = self.live.0.db.write().await?;
                    sqlx::query!("UPDATE live_recordings SET work_id = ?2, want_id = ?3 WHERE id = ?1", id, work, want)
                        .execute(&mut *tx)
                        .await?;
                    tx.commit().await?;
                }
                Err(err) => tracing::warn!(rule = %rule.id, "a recording's work can't be found or made: {err}"),
            }
            candidate.row = Some((id, RecordingState::Scheduled));
        }

        // Who gets a connection. A recording under way keeps the
        // connection it has, for the times it records, whether or not a
        // rule still wants it.
        let under_way_of = |id: Uuid| {
            existing.iter().find(|e| e.id == id && e.state == RecordingState::Recording).map(|e| Wanted {
                priority: 0,
                made: 0,
                airings: vec![Airing { channel: e.channel, start: e.start, stop: e.stop }],
                under_way: Some(0),
                work: e.work,
                library: e.library,
            })
        };
        let mut ids: Vec<Option<Uuid>> = Vec::new();
        let mut wanted: Vec<Wanted> = Vec::new();
        for c in &candidates {
            let rule = &rules[c.rule];
            ids.push(c.row.map(|r| r.0));
            if let Some(w) = c.row.and_then(|(id, _)| under_way_of(id)) {
                wanted.push(Wanted { priority: i32::try_from(rule.priority).unwrap_or(0), made: rule.created, ..w });
                continue;
            }
            let airings: Vec<Airing> = c
                .airings
                .iter()
                .map(|a| Airing { channel: a.channel, start: a.start - rule.before, stop: a.stop + rule.after })
                .collect();
            wanted.push(Wanted {
                priority: i32::try_from(rule.priority).unwrap_or(0),
                made: rule.created,
                airings,
                under_way: None,
                work: c.work,
                library: rule.library,
            });
        }
        for e in existing.iter().filter(|e| e.state == RecordingState::Recording) {
            if !ids.contains(&Some(e.id))
                && let Some(w) = under_way_of(e.id)
            {
                ids.push(Some(e.id));
                wanted.push(w);
            }
        }
        let channels: HashSet<Uuid> = wanted.iter().flat_map(|w| w.airings.iter().map(|a| a.channel)).collect();
        let capacity = self.capacity(&channels).await?;
        let placed = plan::place(&wanted, &capacity);

        let mut touched: HashSet<Uuid> = HashSet::new();
        let mut kept: HashSet<Uuid> = HashSet::new();
        for (i, candidate) in candidates.iter().enumerate() {
            let Some((id, state)) = candidate.row else { continue };
            kept.insert(id);
            if state == RecordingState::Recording {
                continue;
            }
            let rule = &rules[candidate.rule];
            let first = candidate.airings.first().map(|a| a.start);
            let id_of = |other: usize| ids.get(other).copied().flatten();
            let mut conflicts = ConflictInfo::default();
            let (state, airing, reason, shares) = match &placed[i] {
                Placed::Records(a) => (RecordingState::Scheduled, *a, None, None),
                Placed::Shares(other) => (RecordingState::Scheduled, 0, None, id_of(*other)),
                Placed::Conflict { airing, at, slots, blockers } => {
                    conflicts.ids = blockers.iter().filter_map(|&o| id_of(o)).collect();
                    conflicts.shortage = Some(Shortage { at: *at, required: slots + 1, available: *slots });
                    (RecordingState::Conflict, *airing, Some("conflict"), None)
                }
                Placed::NoFeed => (RecordingState::Conflict, 0, Some("no_feed"), None),
            };
            let Some(a) = candidate.airings.get(airing) else { continue };
            let moved =
                (state == RecordingState::Scheduled && Some(a.start) != first && airing > 0).then_some(first).flatten();
            if self.update_recording(id, rule, a, state, reason, &conflicts, shares, moved).await? {
                touched.insert(rule.profile);
                // Its want waits for the new airing; one met stays met.
                if let Some(e) = existing.iter().find(|e| e.id == id)
                    && let Some(want) = e.want
                    && self.catalog.want_state(want).await?.as_deref() == Some("wanted")
                    && let Err(err) = self.catalog.change_want(want, "wanted", None, Some(a.stop + rule.after)).await
                {
                    tracing::warn!("a recording's want can't be changed: {err}");
                }
            }
        }
        // What no rule wants any longer, still to come, goes, with its want.
        for e in &existing {
            // One sharing a recording under way waits for it to finish.
            let sharing = e
                .shares
                .is_some_and(|other| existing.iter().any(|o| o.id == other && o.state == RecordingState::Recording));
            if kept.contains(&e.id) || e.state == RecordingState::Recording || waiting.contains(&e.profile) || sharing {
                continue;
            }
            let mut tx = self.live.0.db.write().await?;
            let gone =
                sqlx::query!("DELETE FROM live_recordings WHERE id = ?1 AND state IN ('scheduled', 'conflict')", e.id)
                    .execute(&mut *tx)
                    .await?
                    .rows_affected();
            tx.commit().await?;
            if gone == 0 {
                continue;
            }
            if let Some(want) = e.want {
                let _ = self.catalog.drop_want(want).await;
            }
            touched.insert(e.profile);
        }
        // New ones count as changes too.
        for c in &candidates {
            if let Some((id, _)) = c.row
                && !existing.iter().any(|e| e.id == id)
            {
                touched.insert(rules[c.rule].profile);
            }
        }
        let raises: HashMap<_, _> = candidates
            .iter()
            .zip(&placed)
            .filter_map(|(c, p)| {
                let rule = &rules[c.rule];
                (matches!(p, Placed::Conflict { .. }) && rule.priority < 2).then(|| (rule.id, OnceLock::new()))
            })
            .collect();
        let preview = (!raises.is_empty()).then(|| {
            let entries = candidates
                .iter()
                .enumerate()
                .map(|(i, c)| {
                    let rule = &rules[c.rule];
                    let airing = match placed[i] {
                        Placed::Records(a) => a,
                        _ => 0,
                    };
                    PreviewEntry {
                        id: ids[i],
                        rule: rule.id,
                        owner: rule.profile,
                        title: c.airings[airing].title.clone(),
                    }
                })
                .collect();
            Arc::new(PreviewPlan { wanted, capacity, placed, entries, raises })
        });
        *self.preview.lock().unwrap_or_else(PoisonError::into_inner) = preview;
        if !touched.is_empty() {
            let mut profiles: Vec<Uuid> = touched.into_iter().collect();
            profiles.sort_unstable();
            let _ = self.changes.send(super::RecordingChange::Schedule { profiles });
        }
        Ok(())
    }

    async fn existing(&self, now: i64) -> Result<Vec<Existing>, LiveError> {
        let stopping = self.under_way_json();
        let rows = sqlx::query!(
            r#"SELECT id AS "id: Uuid", rule_id AS "rule: Uuid", program_key, state, channel_id AS "channel: Uuid",
                      start, stop, library_id AS "library: Uuid", work_id AS "work: Uuid",
                      want_id AS "want: Uuid", profile_id AS "profile: Uuid", shares AS "shares: Uuid"
               FROM live_recordings
               WHERE state IN ('scheduled', 'conflict') AND stop > ?1 OR state = 'recording'
                  OR (state = 'canceled' AND id IN (SELECT unhex(value) FROM json_each(?2)))"#,
            now,
            stopping
        )
        .fetch_all(self.live.0.db.read())
        .await?;
        Ok(rows
            .into_iter()
            .map(|r| Existing {
                id: r.id,
                rule: r.rule,
                key: r.program_key,
                // One canceled whose task hasn't let go yet holds its
                // connection as one under way does, but is never imported:
                // nothing shares it (no work).
                state: match RecordingState::parse(&r.state) {
                    RecordingState::Canceled => RecordingState::Recording,
                    state => state,
                },
                work: if r.state == "canceled" { None } else { r.work },
                channel: r.channel,
                start: r.start,
                stop: r.stop,
                library: r.library,
                want: r.want,
                profile: r.profile,
                shares: r.shares,
            })
            .collect())
    }

    /// The providers each of `channels` can be recorded through, and their
    /// connections. Where none of a channel's feeds plays, those that only
    /// didn't play count, its channel doubtful: a recording tries them
    /// again when its airing comes, as a tuner tries offline feeds last.
    async fn capacity(&self, channels: &HashSet<Uuid>) -> Result<Capacity, LiveError> {
        let mut capacity = Capacity::default();
        let mut set: HashMap<Uuid, Option<i64>> = HashMap::new();
        for &channel in channels {
            let feeds = self.live.feeds_of(channel).await?;
            let doubtful = feeds.iter().all(|f| f.offline()) && feeds.iter().any(|f| !f.withdrawn);
            if doubtful {
                capacity.doubtful.insert(channel);
            }
            let mut providers: Vec<Uuid> = Vec::new();
            for feed in feeds.iter().filter(|f| if doubtful { !f.withdrawn } else { !f.offline() }) {
                if !providers.contains(&feed.provider) {
                    providers.push(feed.provider);
                }
                set.insert(feed.provider, feed.limit);
            }
            capacity.providers.insert(channel, providers);
        }
        for (provider, limit) in set {
            capacity.limits.insert(provider, self.tuning.limit(provider, limit).await);
        }
        Ok(capacity)
    }

    async fn insert_recording(
        &self,
        id: Uuid,
        rule: &RuleRow,
        key: &str,
        a: &AiringRow,
        now: i64,
    ) -> Result<(), LiveError> {
        let (start, stop) = (a.start - rule.before, a.stop + rule.after);
        let categories = serde_json::to_string(&a.categories).unwrap_or_else(|_| "[]".into());
        let mut tx = self.live.0.db.write().await?;
        sqlx::query!(
            "INSERT INTO live_recordings (id, rule_id, profile_id, library_id, program_key, channel_id, channel_name,
                 program_start, program_stop, start, stop, title, subtitle, description, season, episode, year,
                 state, created, categories)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, 'scheduled', ?18, ?19)",
            id,
            rule.id,
            rule.profile,
            rule.library,
            key,
            a.channel,
            a.channel_name,
            a.start,
            a.stop,
            start,
            stop,
            a.title,
            a.subtitle,
            a.description,
            a.season,
            a.episode,
            a.year,
            now,
            categories
        )
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(())
    }

    /// Writes what the schedule decided of a recording; whether anything
    /// changed.
    #[allow(clippy::too_many_arguments, reason = "one recording's every decision")]
    async fn update_recording(
        &self,
        id: Uuid,
        rule: &RuleRow,
        a: &AiringRow,
        state: RecordingState,
        reason: Option<&str>,
        conflicts: &ConflictInfo,
        shares: Option<Uuid>,
        moved: Option<i64>,
    ) -> Result<bool, LiveError> {
        let (start, stop) = (a.start - rule.before, a.stop + rule.after);
        let s = state.as_str();
        let conflicts = if conflicts.shortage.is_none() {
            "[]".to_owned()
        } else {
            serde_json::to_string(conflicts).unwrap_or_else(|_| "[]".into())
        };
        let categories = serde_json::to_string(&a.categories).unwrap_or_else(|_| "[]".into());
        let mut tx = self.live.0.db.write().await?;
        let changed = sqlx::query!(
            "UPDATE live_recordings SET channel_id = ?2, channel_name = ?3, program_start = ?4, program_stop = ?5,
                 start = ?6, stop = ?7, title = ?8, subtitle = ?9, description = ?10, season = ?11, episode = ?12,
                 year = ?13, state = ?14, reason = ?15, conflicts = ?16, shares = ?17, moved_from = ?18,
                 library_id = ?19, categories = ?20
             WHERE id = ?1 AND NOT (channel_id = ?2 AND channel_name = ?3 AND program_start = ?4 AND program_stop = ?5
                 AND start = ?6 AND stop = ?7 AND title = ?8 AND subtitle IS ?9 AND description IS ?10
                 AND season IS ?11 AND episode IS ?12 AND year IS ?13 AND state = ?14 AND reason IS ?15
                 AND conflicts = ?16 AND shares IS ?17 AND moved_from IS ?18 AND library_id = ?19
                 AND categories = ?20)
                 AND state IN ('scheduled', 'conflict')",
            id,
            a.channel,
            a.channel_name,
            a.start,
            a.stop,
            start,
            stop,
            a.title,
            a.subtitle,
            a.description,
            a.season,
            a.episode,
            a.year,
            s,
            reason,
            conflicts,
            shares,
            moved,
            rule.library,
            categories
        )
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(changed > 0)
    }

    /// Recordings whose airing passed without them are missed: their
    /// want too.
    pub(super) async fn pass_missed(&self) -> Result<(), LiveError> {
        let now = self.live.now();
        let passed = sqlx::query!(
            r#"SELECT id AS "id: Uuid", profile_id AS "profile: Uuid", want_id AS "want: Uuid", state, reason,
                      shares AS "shares: Uuid"
               FROM live_recordings WHERE state IN ('scheduled', 'conflict') AND stop <= ?1"#,
            now
        )
        .fetch_all(self.live.0.db.read())
        .await?;
        for p in passed {
            // One shared is the other's to finish, while it records or
            // imports: a delete of the other during its import still
            // hands it what was recorded.
            if let Some(other) = p.shares
                && p.state == "scheduled"
            {
                if self.running.lock().unwrap_or_else(std::sync::PoisonError::into_inner).contains_key(&other) {
                    continue;
                }
                let state = sqlx::query_scalar!("SELECT state FROM live_recordings WHERE id = ?1", other)
                    .fetch_optional(self.live.0.db.read())
                    .await?;
                if matches!(state.as_deref(), Some("scheduled" | "recording")) {
                    continue;
                }
            }
            let reason = if p.state == "conflict" {
                p.reason.unwrap_or_else(|| "conflict".into())
            } else {
                "not_started".into()
            };
            self.set_state(p.id, RecordingState::Missed, Some(&reason)).await?;
            if let Some(want) = p.want {
                let _ = self.catalog.change_want(want, "missed", Some(&reason), None).await;
            }
            self.changed(p.id, p.profile, RecordingState::Missed);
        }
        Ok(())
    }

    /// Recordings that ended long ago are forgotten, and their wants.
    pub(super) async fn forget_old(&self) -> Result<(), LiveError> {
        let before = self.live.now() - super::KEPT_FOR;
        let mut tx = self.live.0.db.write().await?;
        sqlx::query!(
            "DELETE FROM live_recordings WHERE state IN ('missed', 'failed', 'canceled') AND stop < ?1 AND rule_id IS NULL",
            before
        )
        .execute(&mut *tx)
        .await?;
        sqlx::query!("DELETE FROM live_recordings WHERE state IN ('missed', 'failed') AND stop < ?1", before)
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        if let Err(err) = self.catalog.forget_wants(before).await {
            tracing::warn!("old wants can't be forgotten: {err}");
        }
        Ok(())
    }
}
