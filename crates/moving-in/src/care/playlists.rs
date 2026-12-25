//! Moving in's playlists (moving-in.md#the-librarys-care): each person's
//! video playlists, read as that person, a smart one's filter translated
//! where it can be, person by person.

use std::collections::HashMap;
use std::time::Duration;

use catalog::{CatalogError, PlaylistWritten, SmartRule};
use integrations::Secret;
use jobs::{JobCx, JobError};
use uuid::Uuid;

use super::{Found, Halt, not_kept, plex_down, plex_ok, record, sign_in};
use crate::MovingIn;
use crate::filters;
use crate::plex::{self, Item, PlexError, PlexServer};
use crate::run::{Reached, Step, brought, failed};
use crate::store::{self, Run};
use crate::types::{BroughtAs, MoveStateName, PlaylistBrought};

/// Keeps what Plex's playlist `key` became, `profile`'s playlist `id`, in
/// the transaction that wrote it.
async fn record_playlist(
    tx: &mut sqlx::Transaction<'static, sqlx::Sqlite>,
    run: &Run,
    key: &str,
    profile: Uuid,
    id: Uuid,
    outcome: &PlaylistBrought,
) -> Result<(), db::DbError> {
    let value = record(run, profile, outcome).to_string();
    store::Store::set_brought_in(tx, &run.server_id, "playlist", key, Some(id), Some(&value)).await
}

/// Counts the titles a playlist didn't take as it was written. Those it had
/// no room for are here, so they aren't counted as not found. A smart one
/// may find more than it lists.
fn playlist_left_out(outcome: &mut PlaylistBrought, written: &PlaylistWritten) {
    outcome.works = outcome.works.saturating_sub((written.left_out + written.no_room) as u64);
    outcome.not_found += written.left_out as u64;
    outcome.works = outcome.works.min(catalog::ENTRIES_AT_MOST as u64);
    if written.no_room > 0 {
        outcome.problem = Some("catalog.playlists.tooManyEntries".to_owned());
    }
}

impl MovingIn {
    /// Each person's video playlists, read as them.
    pub(crate) async fn playlists(&self, run: &mut Run, job: &JobCx) -> Result<Step, JobError> {
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(sign_in()),
            Reached::Unreachable => return Ok(plex_down()),
        };
        let found = self.found_map(run).await?;
        let people: Vec<(String, Uuid)> =
            run.progress.people.iter().filter_map(|p| Some((p.plex_user.clone(), p.profile?))).collect();
        let mut tags = HashMap::new();
        for (plex_user, profile) in people {
            let done = format!("playlists:{plex_user}");
            if run.progress.care.done.contains(&done) {
                continue;
            }
            let before = run.progress.clone();
            let Some(choice) = run.choices.people.iter().find(|p| p.plex_user == plex_user).cloned() else {
                continue;
            };
            let theirs = if choice.owner {
                Some(token.clone())
            } else {
                match self.person_token(run, &choice, &token).await {
                    Ok(theirs) => theirs,
                    Err(PlexError::Refused) => None,
                    Err(err) => {
                        tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                        return Ok(plex_down());
                    }
                }
            };
            let listed = match &theirs {
                Some(theirs) => halted!(run, before, plex_ok(server.playlists(theirs).await, false)),
                None => None,
            };
            match (theirs, listed) {
                (Some(theirs), Some(listed)) => {
                    for item in listed.iter().filter(|p| p.playlist_type.as_deref().is_none_or(|t| t == "video")) {
                        let outcome = halted!(
                            run,
                            before,
                            self.bring_playlist(
                                run, &server, &token, &theirs, &found, &plex_user, profile, item, &mut tags
                            )
                            .await
                        );
                        if outcome.playlist.is_some()
                            && let Some(p) = run.progress.people.iter_mut().find(|p| p.plex_user == plex_user)
                        {
                            p.playlists += 1;
                        }
                        run.progress.care.playlists.push(outcome);
                    }
                }
                // Plex asks for their PIN, which a restart forgets, or
                // won't let theirs be read: the report says so.
                _ => {
                    if let Some(p) = run.progress.people.iter_mut().find(|p| p.plex_user == plex_user)
                        && !p.not_kept.iter().any(|n| n == "playlists_unread")
                    {
                        p.not_kept.push("playlists_unread".to_owned());
                    }
                }
            }
            run.progress.care.done.push(done);
            self.save(run).await?;
            let going = self.tell(run, MoveStateName::Running).await?;
            if job.should_stop() || !going {
                return Ok(Step::Wait(Duration::ZERO, None));
            }
        }
        let count = |how: BroughtAs| run.progress.care.playlists.iter().filter(|c| c.how == how).count() as u64;
        let counts = [
            ("manual", count(BroughtAs::Manual)),
            ("smart", count(BroughtAs::Smart)),
            ("as_listed", count(BroughtAs::AsListed)),
            ("found_again", count(BroughtAs::FoundAgain)),
            ("not_made", count(BroughtAs::NotMade)),
            ("removed_here", count(BroughtAs::RemovedHere)),
        ];
        for (name, n) in counts {
            brought(run, name, n);
        }
        Ok(Step::Next)
    }

    #[expect(clippy::too_many_arguments, reason = "what bringing a playlist reads")]
    async fn bring_playlist(
        &self,
        run: &Run,
        server: &PlexServer,
        token: &Secret,
        theirs: &Secret,
        found: &Found,
        plex_user: &str,
        profile: Uuid,
        item: &Item,
        tags: &mut HashMap<(String, String), HashMap<String, String>>,
    ) -> Result<PlaylistBrought, Halt> {
        let catalog = &self.inner.catalog;
        let title: String = plex::trimmed(&item.title).chars().take(catalog::PLAYLIST_TITLE_AT_MOST).collect();
        let mut outcome = PlaylistBrought {
            plex_user: plex_user.to_owned(),
            plex_key: item.rating_key.clone(),
            title: title.clone(),
            playlist: None,
            how: BroughtAs::Manual,
            works: 0,
            not_found: 0,
            not_kept: Vec::new(),
            problem: None,
        };
        if title.is_empty() {
            outcome.how = BroughtAs::NotMade;
            outcome.problem = Some("catalog.playlists.titleEmpty".to_owned());
            return Ok(outcome);
        }
        let key = format!("{plex_user}:{}", item.rating_key);
        // Made by this move before it halted: as it was, unless it was
        // deleted here since.
        if let Some((mut made, _)) = self.made_by_this_move::<PlaylistBrought>(run, "playlist", &key).await? {
            if let Some(id) = made.playlist
                && catalog.playlist_owner(id).await?.is_none()
            {
                (made.playlist, made.how, made.problem) = (None, BroughtAs::RemovedHere, None);
            }
            return Ok(made);
        }
        let items = plex_ok(server.playlist_items(theirs, &item.rating_key).await, false)?;
        let unread = items.is_none();
        let (works, not_found) = self.works_of(found, &items.unwrap_or_default(), None, false).await?;
        outcome.works = works.len() as u64;
        outcome.not_found = not_found;
        let mut earlier = None;
        if let Some(thing) = self.inner.store.brought_thing(&run.server_id, "playlist", &key).await?
            && let Some(id) = thing.target
        {
            earlier = catalog.playlist(profile, id).await?;
            // Removed here since (not moved to another profile, nor this
            // person's profile another now): it stays removed.
            if earlier.is_none()
                && catalog.playlist_owner(id).await?.is_none()
                && Self::container_of(&thing) == Some(profile)
            {
                outcome.how = BroughtAs::RemovedHere;
                return Ok(outcome);
            }
        }
        if earlier.is_none() {
            let lower = catalog::alike(&title);
            earlier = catalog.playlists(profile).await?.into_iter().find(|p| catalog::alike(&p.title) == lower);
        }
        // Found again: it gets the titles it lacks, a smart one none.
        if let Some(earlier) = earlier {
            outcome.playlist = Some(earlier.id);
            outcome.how = BroughtAs::FoundAgain;
            outcome.problem = (unread && !earlier.smart()).then(|| "plex_unreadable".to_owned());
            let filled = async {
                let mut tx = self.inner.store.db().write().await?;
                match catalog.fill_moved_playlist(&mut tx, profile, earlier.id, &works).await? {
                    Some(written) => playlist_left_out(&mut outcome, &written),
                    // Deleted here meanwhile: it stays so.
                    None => {
                        (outcome.playlist, outcome.how, outcome.problem) = (None, BroughtAs::RemovedHere, None);
                    }
                }
                record_playlist(&mut tx, run, &key, profile, earlier.id, &outcome).await?;
                tx.commit().await?;
                Ok::<_, CatalogError>(())
            };
            self.write(run, filled).await??;
            return Ok(outcome);
        }
        let mut rule = None;
        if item.smart {
            match item.content.as_deref() {
                Some(content) => {
                    let filter = filters::read(content);
                    rule = self.playlist_rule(run, server, token, &filter, &mut outcome, tags).await?;
                }
                None => outcome.not_kept.push(not_kept("content", "value", "Plex didn't give the playlist's filter")),
            }
            outcome.how = if rule.is_some() { BroughtAs::Smart } else { BroughtAs::AsListed };
        }
        // Plex refusing its titles leaves it unmade, not made empty, unless
        // its rule alone makes it.
        if unread && rule.is_none() {
            outcome.how = BroughtAs::NotMade;
            outcome.problem = Some("plex_unreadable".to_owned());
            return Ok(outcome);
        }
        let made = loop {
            // As one, so a move halted at any moment leaves none of it or all.
            let made = async {
                let mut tx = self.inner.store.db().write().await?;
                let written = catalog.make_moved_playlist(&mut tx, profile, &title, rule.as_ref(), &works).await?;
                let mut outcome = outcome.clone();
                outcome.playlist = Some(written.id);
                playlist_left_out(&mut outcome, &written);
                record_playlist(&mut tx, run, &key, profile, written.id, &outcome).await?;
                tx.commit().await?;
                Ok::<_, CatalogError>(outcome)
            };
            match self.write(run, made).await? {
                // A collection its rule names was made smart since the rule
                // was worked out: it comes as Plex lists it, if it does.
                Err(CatalogError::Rule(problem)) if rule.is_some() => {
                    rule = None;
                    outcome.not_kept.retain(|n| n.why != "order");
                    outcome.not_kept.push(not_kept("rule", "value", &problem.to_string()));
                    outcome.how = BroughtAs::AsListed;
                    if unread {
                        outcome.how = BroughtAs::NotMade;
                        outcome.problem = Some("plex_unreadable".to_owned());
                        return Ok(outcome);
                    }
                }
                made => break made,
            }
        };
        match made {
            Ok(made) => Ok(made),
            Err(CatalogError::Invalid { why, .. }) => {
                outcome.how = BroughtAs::NotMade;
                outcome.problem = Some(why.to_owned());
                Ok(outcome)
            }
            Err(err) => Err(err.into()),
        }
    }

    /// A smart playlist's rule, where its filter translates: a playlist's
    /// rule here looks in every library, so it names the one Plex's looks
    /// in, whether or not another holds the same kind yet.
    async fn playlist_rule(
        &self,
        run: &Run,
        server: &PlexServer,
        token: &Secret,
        filter: &filters::Filter,
        outcome: &mut PlaylistBrought,
        tags: &mut HashMap<(String, String), HashMap<String, String>>,
    ) -> Result<Option<SmartRule>, Halt> {
        let brought = filter
            .section
            .as_ref()
            .and_then(|s| run.progress.libraries.iter().find(|l| l.section == *s))
            .and_then(|l| l.library);
        let here = match brought {
            Some(id) => self.inner.catalog.library(id).await.map_err(failed)?,
            None => None,
        };
        let Some(catalog::Library { id: library, kind, .. }) = here.map(|h| h.library) else {
            outcome.not_kept.push(not_kept(
                "library",
                "other_libraries",
                "The library Plex's filter lists wasn't brought",
            ));
            return Ok(None);
        };
        let section = filter.section.clone().unwrap_or_default();
        let names = self.tags_for(server, token, &section, filter, tags).await?;
        let collections = self.collections_by_title(library).await?;
        match filters::translate(filter, &names, &collections, Some(&kind)) {
            Ok(translated) => match SmartRule::parse(&translated.rule).and_then(|rule| rule.in_library(library)) {
                Ok(rule) => {
                    outcome.not_kept.extend(translated.notes);
                    Ok(Some(rule))
                }
                Err(problem) => {
                    outcome.not_kept.push(not_kept("rule", "value", &problem.to_string()));
                    Ok(None)
                }
            },
            Err(problems) => {
                outcome.not_kept = problems;
                Ok(None)
            }
        }
    }
}
