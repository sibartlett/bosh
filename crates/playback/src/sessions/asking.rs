//! The quality and the subtitles a play request plays with: those asked
//! for, else those carried on from the session it replaces, else the
//! profile's own choices; and those the person chose, kept once it plays.

use std::time::Duration;

use catalog::{SubtitleChoice, SubtitlesWanted, TrackLike, WorkToPlay};
use uuid::Uuid;

use super::candidates::Candidate;
use super::{PlayRequest, Playback, PlayedQuality, Session, SubtitlesAsked, Who};
use crate::automatic::{self, Automatic, Lowered};
use crate::choices;
use crate::network::NetworkId;
use crate::profile::DeviceProfile;
use crate::quality::{Offered, Quality, QualityId};
use crate::reason::Reason;
use crate::subtitles::{self, Wanted};

/// The quality a play request plays at.
pub(super) struct Asking {
    chosen: Quality,
    /// The person chose it: it's kept for the device once its session
    /// starts.
    save: bool,
    /// The Automatic it carries on, from the session it replaces.
    carried: Option<Automatic>,
    /// The network's memory where Automatic starts afresh: what it carries,
    /// and how long ago that was set.
    remembered: Option<(u32, Duration)>,
    /// The network whose memory goes once it plays: Automatic picked over
    /// another quality.
    forget: Option<NetworkId>,
}

impl Asking {
    /// What plays on a copy offering `offered`, the Original's bitrate
    /// `original_kbps`: `None`, the Original.
    pub(super) fn on(&self, offered: &[Offered], original_kbps: Option<u32>) -> Option<QualityId> {
        match self.chosen {
            Quality::Original => None,
            // One it doesn't offer plays the Original (playback.md#quality).
            Quality::Fixed(id) => offered.iter().any(|o| o.id == id).then_some(id),
            Quality::Auto => match &self.carried {
                Some(auto) => auto.on(offered),
                None => automatic::start_at(offered, original_kbps, self.remembered.map(|r| r.0)),
            },
        }
    }
}

/// The subtitles a request wants, and what the session it replaces had
/// on its copy, which that copy shows again.
pub(super) struct Subtitled {
    pub(super) wanted: Wanted,
    pub(super) replaced: Option<Replaced>,
}

/// What a replaced session had on its copy: the subtitles it shows again,
/// and what of them was asked for by name (`Session::subtitles_asked`),
/// carried on as it was, so a track only shown isn't taken for one asked.
pub(super) struct Replaced {
    pub(super) copy: Uuid,
    pub(super) had: Wanted,
    pub(super) asked: Option<Option<i64>>,
    /// The choice its track was found for (`Session::subtitles_for`).
    pub(super) liked: Option<TrackLike>,
}

impl Playback {
    /// The quality a request plays at: the one asked for (kept as the
    /// device's choice when the person chose it), else the device's
    /// choice, else Automatic; in Automatic, the title's carried on from the
    /// session it replaces, or else where the network's memory puts it.
    pub(super) async fn asking(&self, who: Who, request: &PlayRequest) -> Asking {
        let chosen = match request.quality {
            Some(quality) => quality,
            None => match choices::chosen(&self.inner.db, who.profile, who.device).await {
                Ok(chosen) => chosen.unwrap_or(Quality::Auto),
                Err(err) => {
                    tracing::warn!("the quality chosen can't be read: {err}");
                    Quality::Auto
                }
            },
        };
        let save = request.choose_quality && request.quality.is_some();
        if chosen != Quality::Auto {
            return Asking { chosen, save, carried: None, remembered: None, forget: None };
        }
        let now = self.now();
        // At home, Automatic starts at the Original: a step down there is
        // the server or the device falling behind more than the network.
        // Told before the state is locked, as the server's networks may be
        // read again.
        let home = self.at_home(request.client.path_home, request.address) == Some(true);
        let state = self.state();
        let replaced = request.replaces.and_then(|id| state.sessions.get(&id)).filter(|s| s.profile == who.profile);
        // A session kept while another gets ready gave its Automatic to
        // that one.
        let carrying = replaced
            .and_then(|s| s.kept.and_then(|(by, _)| state.sessions.get(&by)).filter(|by| by.ended.is_none()))
            .or(replaced);
        let carried =
            carrying.filter(|s| s.work == request.work && s.chosen == Quality::Auto).and_then(|s| s.auto.clone());
        // Automatic picked over another quality starts afresh, and forgets
        // what the network carried (playback.md#automatic).
        let picked = carrying.is_some_and(|s| s.chosen != Quality::Auto);
        let network = request.address.and_then(|address| {
            let networks = state.networks.as_ref()?;
            Some(networks.id(who.profile, who.device, address))
        });
        let (remembered, forget) = match (&carried, network, state.networks.as_ref()) {
            (None, Some(id), Some(_)) if picked => (None, Some(id)),
            (None, Some(_), Some(_)) if home => (None, None),
            (None, Some(id), Some(networks)) => (networks.get(now, id), None),
            _ => (None, None),
        };
        Asking { chosen, save, carried, remembered, forget }
    }

    /// The subtitles a request wants: those asked for, else the profile's
    /// choice for the show or movie, else its `setting`.
    pub(super) async fn subtitles_wanted(
        &self,
        who: Who,
        request: &PlayRequest,
        setting: Option<SubtitlesWanted>,
    ) -> Wanted {
        match request.subtitles {
            SubtitlesAsked::Off => Wanted::Off,
            SubtitlesAsked::Track(index) => Wanted::Track(index),
            SubtitlesAsked::Unasked => subtitles::wanted(&self.inner.catalog, who.profile, request.work, setting).await,
        }
    }

    /// What the session a request replaces had on its copy, when the
    /// request names no subtitles and the profile hasn't chosen Off: the
    /// subtitles it was asked for by name, else the track it showed for
    /// the profile's choice. On that copy they show again, rather than
    /// another track as like the choice (two untitled English SubRip
    /// tracks); another copy gets the one most like the choice. A track
    /// the setting or the file's flags found is found again, over the
    /// audio now asked for. A session kept while another of the work
    /// gets ready gave its place to that one, whose track it is (the person
    /// may just have picked it).
    pub(super) fn replaced_subtitles(&self, who: Who, request: &PlayRequest, wanted: &Wanted) -> Option<Replaced> {
        if matches!(wanted, Wanted::Off | Wanted::Track(_)) {
            return None;
        }
        let state = self.state();
        let ours = |s: &&Session| s.profile == who.profile && s.work == request.work;
        let replaced = state.sessions.get(&request.replaces?).filter(ours)?;
        let replaced = replaced
            .kept
            .and_then(|(by, _)| state.sessions.get(&by))
            .filter(|by| by.ended.is_none() && ours(by))
            .unwrap_or(replaced);
        let (had, liked) = match (replaced.subtitles_asked, wanted) {
            (Some(Some(track)), _) => (Wanted::Track(track), None),
            (Some(None), _) => (Wanted::Off, None),
            // Its track was found for the choice still made.
            (None, Wanted::Like(like)) if replaced.subtitles_for.as_ref() == Some(like) => {
                (Wanted::Track(replaced.subtitles.as_ref()?.track), Some(like.clone()))
            }
            (None, _) => return None,
        };
        Some(Replaced { copy: replaced.copy, had, asked: replaced.subtitles_asked, liked })
    }

    /// Once its session starts: subtitles the person asked for are kept as
    /// the profile's choice for the show or movie, by what the track is
    /// like. A track the copy hasn't keeps nothing.
    /// A track's index is its copy's: one asked for without naming the
    /// copy may be another track in the copy that played, and isn't kept.
    pub(super) async fn subtitles_asked(
        &self,
        who: Who,
        work: &WorkToPlay,
        request: &PlayRequest,
        candidate: &Candidate<'_>,
    ) {
        if !request.choose_subtitles {
            return;
        }
        if matches!(request.subtitles, SubtitlesAsked::Track(_)) && request.copy.is_none() {
            return;
        }
        let choice = match request.subtitles {
            SubtitlesAsked::Unasked => return,
            SubtitlesAsked::Off => SubtitleChoice::Off,
            SubtitlesAsked::Track(index) => {
                let Some(track) =
                    candidate.media.as_ref().and_then(|m| subtitles::tracks(m).find(|t| t.index == index))
                else {
                    return;
                };
                SubtitleChoice::Like(subtitles::like(track))
            }
        };
        if let Err(err) = self.inner.catalog.choose_subtitles(who.profile, work.id, &choice).await {
            tracing::warn!("the subtitles chosen can't be kept: {err}");
        }
    }

    /// Once its session starts: the quality asked for is kept as the
    /// device's choice, and the network's memory forgotten for Automatic
    /// picked anew.
    pub(super) async fn asked(&self, who: Who, asking: &Asking) {
        if let Some(id) = asking.forget {
            let now = self.now();
            if let Some(networks) = self.state().networks.as_mut() {
                networks.set(now, id, None);
            }
        }
        if asking.save
            && let Err(err) = choices::choose(
                &self.inner.db,
                self.inner.context.clock().now(),
                who.profile,
                who.device,
                asking.chosen,
            )
            .await
        {
            tracing::warn!("a quality chosen can't be kept: {err}");
        }
    }

    /// The session's quality, and its Automatic begun at it: what it plays,
    /// what the copy offers, and the reasons with Automatic's.
    pub(super) fn quality_of(
        &self,
        session: &mut Session,
        candidate: &Candidate<'_>,
        asking: &Asking,
        profile: &DeviceProfile,
        adaptive: bool,
    ) -> (PlayedQuality, Vec<Reason>) {
        let decision = &candidate.decision;
        let playing = candidate.quality;
        let server_choice = candidate.original_at;
        let mut reasons = decision.reasons.clone();
        session.chosen = asking.chosen;
        if asking.chosen == Quality::Auto {
            let mut auto = asking
                .carried
                .clone()
                .unwrap_or_else(|| Automatic::new(self.now(), playing, playing.and(asking.remembered.map(|r| r.1))));
            auto.began(
                playing,
                &candidate.offered,
                candidate.original_kbps,
                server_choice.is_some(),
                adaptive,
                profile.seamless_switch,
            );
            if playing.is_some() {
                // A reason of Automatic's rather than the choice's.
                reasons.retain(|r| *r != Reason::Quality);
                reasons.push(match auto.lowered() {
                    _ if auto.from_memory() => Reason::StartedNetwork,
                    Some(Lowered::Device) => Reason::LoweredDevice,
                    _ => Reason::LoweredNetwork,
                });
            }
            session.auto = Some(auto);
        }
        let quality =
            PlayedQuality { chosen: asking.chosen, playing, offered: candidate.offered.clone(), server_choice };
        (quality, reasons)
    }
}
