//! Plex's DVR recording rules, as Live TV's (moving-in.md#recording-rules):
//! each where its channel is one of this server's and its program is in
//! the guide, made from the program's next airing as one made from the
//! guide is; the rest listed in the report with why.

use jobs::JobError;
use live::LiveError;
use live::recordings::{Asker, Keep, NewRule, RuleKind, RuleMatch, WantedRule};

use crate::MovingIn;
use crate::plex::{self, PlexError, Subscription};
use crate::run::{ASK_AGAIN, Reached, Step, brought, failed};
use crate::store::{Run, Store};
use crate::types::{MoveStateName, RuleBrought};

/// The longest padding Live TV keeps, in seconds.
const PADDING_AT_MOST: u32 = 10_800;

impl MovingIn {
    /// Each of Plex's recording rules, as Live TV's.
    pub(crate) async fn recordings(&self, run: &mut Run) -> Result<Step, JobError> {
        if !run.choices.bring.recording_rules || run.progress.care.done.iter().any(|d| d == "recordings") {
            return Ok(Step::Next);
        }
        let (server, token) = match self.server_for(run).await? {
            Reached::Server(reached) => *reached,
            Reached::NeedsSignIn => return Ok(Step::Wait(ASK_AGAIN, Some("sign_in"))),
            Reached::Unreachable => return Ok(Step::Wait(ASK_AGAIN, Some("plex"))),
        };
        run.progress.care.problems.retain(|p| p != "recording_rules_unread");
        let rules = match server.subscriptions(&token).await {
            Ok(rules) => rules,
            Err(PlexError::Refused) => return Ok(Step::Wait(ASK_AGAIN, Some("sign_in"))),
            Err(PlexError::Unreachable(err)) => {
                tracing::info!("Plex can't be read while moving in, asked again in a minute: {err}");
                return Ok(Step::Wait(ASK_AGAIN, Some("plex")));
            }
            // A server without a DVR has no rules to give.
            Err(PlexError::NotFound) => Vec::new(),
            // Forbidden (a server whose DVR needs a Plex Pass the account
            // hasn't, the token good for the rest), or not read: the
            // report says so, rather than the rules going without a word.
            Err(err) => {
                tracing::info!("Plex's recording rules can't be read, and stay behind: {err}");
                run.progress.care.problems.push("recording_rules_unread".to_owned());
                Vec::new()
            }
        };
        run.progress.care.recording_rules.clear();
        for rule in &rules {
            let outcome = self.bring_rule(run, rule).await?;
            run.progress.care.recording_rules.push(outcome);
        }
        run.progress.care.done.push("recordings".to_owned());
        self.save(run).await?;
        self.tell(run, MoveStateName::Running).await?;
        let made = run.progress.care.recording_rules.iter().filter(|r| r.made).count() as u64;
        let left = run.progress.care.recording_rules.len() as u64 - made;
        brought(run, "made", made);
        brought(run, "not_made", left);
        Ok(Step::Next)
    }

    async fn bring_rule(&self, run: &Run, rule: &Subscription) -> Result<RuleBrought, JobError> {
        let program = rule.program();
        let title = plex::trimmed(program.map_or(rule.title.as_str(), |p| p.title.as_str()));
        let title = if title.is_empty() { plex::trimmed(&rule.title) } else { title };
        let channel_hint = rule
            .setting("lineupChannel")
            .or_else(|| program.and_then(|p| p.channel_vcn.clone()))
            .or_else(|| program.and_then(|p| p.channel_call_sign.clone()))
            .filter(|c| !c.trim().is_empty());
        let mut outcome = RuleBrought {
            plex_key: rule.key.clone(),
            title: title.clone(),
            rule: None,
            made: false,
            why: None,
            channel: channel_hint.clone(),
            problem: None,
            not_kept: Vec::new(),
        };
        for (setting, part) in [("preferHD", "prefer_hd"), ("replaceLowerQuality", "replace_lower")] {
            if rule.setting(setting).is_some_and(|v| v != "0" && v != "false") {
                outcome.not_kept.push(part.to_owned());
            }
        }
        let Some(recordings) = self.inner.recordings.get() else {
            outcome.why = Some("live_tv_not_set_up".to_owned());
            return Ok(outcome);
        };
        let asker = Asker { profile: run.profile, admin: true };
        // Found again: made by an earlier move, and still here.
        if let Some(earlier) =
            self.inner.store.brought_thing(&run.server_id, "rule", &rule.key).await.map_err(failed)?
            && let Some(id) = earlier.target
        {
            match recordings.rule(&asker, id).await {
                Ok(found) => {
                    outcome.rule = Some(found.id);
                    outcome.made = true;
                }
                // Removed here since: it stays removed.
                Err(LiveError::NotFound(_)) => outcome.why = Some("removed_here".to_owned()),
                Err(err) => return Err(failed(err)),
            }
            return Ok(outcome);
        }
        let library = rule
            .target_section
            .as_ref()
            .and_then(|s| run.progress.libraries.iter().find(|l| l.section == *s))
            .and_then(|l| l.library);
        let Some(library) = library else {
            outcome.why = Some("library_not_brought".to_owned());
            return Ok(outcome);
        };
        let kind = match rule.kind {
            Some(1) => RuleKind::Movie,
            Some(4) => RuleKind::Program,
            _ if rule.setting("onlyNewAirings").is_some_and(|v| v == "1" || v == "true") => RuleKind::New,
            _ => RuleKind::Series,
        };
        let wanted = WantedRule {
            guide_channel: program.and_then(|p| p.channel_identifier.clone()),
            number: rule.setting("lineupChannel").or_else(|| program.and_then(|p| p.channel_vcn.clone())),
            call_sign: program.and_then(|p| p.channel_call_sign.clone()),
            series_id: program.and_then(series_id),
            title,
        };
        let (channel, start, on_channel) = match recordings.match_rule(&wanted).await.map_err(failed)? {
            RuleMatch::Airing { channel, start, on_channel } => (channel, start, on_channel),
            RuleMatch::NotSetUp => {
                outcome.why = Some("live_tv_not_set_up".to_owned());
                return Ok(outcome);
            }
            RuleMatch::NoChannel => {
                outcome.why = Some("channel_not_found".to_owned());
                return Ok(outcome);
            }
            RuleMatch::NoProgram => {
                outcome.why = Some("program_not_found".to_owned());
                return Ok(outcome);
            }
        };
        let minutes = |id: &str| -> Option<u32> {
            let m: i64 = rule.setting(id)?.parse().ok()?;
            Some(u32::try_from(m.max(0)).unwrap_or(u32::MAX).saturating_mul(60).min(PADDING_AT_MOST))
        };
        let number = |id: &str| -> i64 { rule.setting(id).and_then(|v| v.parse().ok()).unwrap_or(0) };
        let (keep, keep_latest) = if number("autoDeletionItemPolicyWatchedLibrary") != 0 {
            (Keep::Watched, None)
        } else {
            match number("autoDeletionItemPolicyUnwatchedLibrary") {
                n if n > 0 => (Keep::Latest, Some(u32::try_from(n.min(1_000)).unwrap_or(1_000))),
                _ => (Keep::All, None),
            }
        };
        let new = NewRule {
            kind,
            channel,
            start,
            library,
            only_this_channel: on_channel && matches!(kind, RuleKind::Series | RuleKind::New),
            padding_before: minutes("startOffsetMinutes"),
            padding_after: minutes("endOffsetMinutes"),
            keep: Some(keep),
            keep_latest,
            priority: None,
        };
        // As one: a rule here with no record would read as one the profile
        // has already.
        let made = async {
            let mut made = recordings.add_new_rule(&asker, new).await?;
            let id = made.id();
            Store::set_brought_in(made.tx(), &run.server_id, "rule", &rule.key, Some(id), None).await?;
            made.save().await
        };
        match self.write(run, made).await? {
            Ok(made) => {
                outcome.rule = Some(made);
                outcome.made = true;
            }
            Err(LiveError::Invalid { why, .. }) => {
                outcome.why = Some("not_kept".to_owned());
                outcome.problem = Some(why.to_owned());
            }
            Err(LiveError::NotFound(_)) => outcome.why = Some("program_not_found".to_owned()),
            Err(err) => return Err(failed(err)),
        }
        Ok(outcome)
    }
}

/// The guide's series id in Plex's guid for a program, where it carries
/// one (`…/SH01234567…` or `…/EP01234567…`, Gracenote's), as the guide
/// keeps it: `SH`, the series' eight digits, and `0000`.
fn series_id(program: &plex::Item) -> Option<String> {
    let guid = program.guid.as_deref()?;
    let last = guid.rsplit(['/', ':']).next()?;
    let upper = last.to_ascii_uppercase();
    let prefix = upper.get(..2)?;
    let digits = upper.get(2..10)?;
    if !matches!(prefix, "SH" | "EP") || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    // A series' episodes share the series' digits.
    Some(format!("SH{digits}0000"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_guid(guid: &str) -> plex::Item {
        serde_json::from_value(serde_json::json!({ "ratingKey": "1", "guid": guid })).unwrap()
    }

    #[test]
    fn series_ids_from_guids() {
        assert_eq!(series_id(&with_guid("plex://episode/EP012345670003")), Some("SH012345670000".to_owned()));
        assert_eq!(
            series_id(&with_guid("com.gracenote.onconnect://show/SH012345670000")),
            Some("SH012345670000".to_owned())
        );
        assert_eq!(series_id(&with_guid("com.gracenote.onconnect://movie/MV012345670000")), None, "a movie");
        assert_eq!(series_id(&with_guid("plex://show/5d9c086")), None);
        assert_eq!(series_id(&with_guid("plex://episode/EP1234567é0")), None, "not cut inside a letter");
    }
}
