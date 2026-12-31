// SPDX-License-Identifier: AGPL-3.0-only
// From Pley's apps/server/src/nearby/casts.rs
// (https://github.com/pley-media-server/pley, commit 63a0e7d90), Copyright (c)
// 2026 the Pley authors: its casts of works, as Bosh's playback sessions
// played with a device profile by model and followed by playback's reports;
// Live TV's casts are left for Live TV.
//! Casts (casting.md#casting-a-title, #the-cast-session). A cast is a
//! playback session like any other, of the caster's profile, on the device:
//! its stream keyed, as the device fetches it itself, and its progress
//! reported by the server, as the device's player reports nothing to Bosh.

pub mod synchronized;

use std::collections::HashSet;
use std::net::SocketAddr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use playback::{
    Asked, Delivery, Limit, Method, PlayError, PlayRequest, PlayState, Played, QueueError, Report, StreamAnswer,
    SubtitlesAsked, Who,
};
use tokio::sync::{mpsc, watch};
use tokio_util::sync::CancellationToken;
use uuid::Uuid;

use crate::airplay::connection::{Channel, Keyed};
use crate::airplay::pairing::{self, Failed};
use crate::airplay::player::Session;
use crate::devices::{Found, Protocol};
use crate::player::{Connected, Ended, Event, Failure, Launched, Media, Player, State as Playing, Subtitle};
use crate::profiles::{self, Model};
use crate::{CastError, Caster, Casting, KNOWN_AT_MOST, State, channels, menu, store};
use playback::subtitled::{self, Named};

/// How long a cast may take to start, all its tries together: past it, it
/// stops as one that failed does (casting.md#casting-a-title).
pub const CAST_WITHIN: Duration = Duration::from_secs(180);
/// How often the device is asked where it is.
const ASK_EVERY: Duration = Duration::from_secs(5);
/// How often playback hears of a cast still starting, so that it doesn't
/// end the session as one gone quiet (after 90 seconds).
const STARTING_EVERY: Duration = Duration::from_secs(20);
/// How often a cast that ended looks whether a newer one starting on its
/// device has played or failed.
pub(crate) const SETTLE_EVERY: Duration = Duration::from_millis(250);
/// A device that drops what it plays this soon after refusing another cast
/// dropped it for that one.
const DROPPED_WITHIN: Duration = Duration::from_secs(10);
/// How long after that a device that still plays what it did has kept it: a
/// status sooner may be from before it let go.
const KEPT_AFTER: Duration = Duration::from_secs(2);
/// How long a cast given up before it was heard of is waited for.
const GIVEN_UP_WITHIN: Duration = Duration::from_secs(300);
/// How many of those are kept for a profile at most.
const GIVEN_UP_AT_MOST: usize = 32;
/// Commands waiting for a cast's follower at most.
const COMMANDS_AT_MOST: usize = 16;
/// The kinds of work a device plays: one video each. Shows and seasons
/// (Next Up), music and channels come later.
const CASTABLE: &[&str] = &["movie", "episode", "video", "extra"];

/// A command to the cast playing on a device.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Control {
    Play,
    Pause,
    /// To this place, in milliseconds.
    Seek(i64),
    Stop,
    /// The device's own volume, 0 to 100: Google Cast devices only.
    Volume(u8),
}

/// A cast starting on a device, for the device menu.
pub(crate) struct Starting {
    pub work: Uuid,
    pub title: String,
    /// The household's profiles that may see the work.
    pub shown_to: Arc<HashSet<Uuid>>,
    /// The device, kept on the menu while the cast starts.
    pub device: Found,
    /// A Live TV channel, in place of a work.
    pub channel: Option<crate::channels::OnChannel>,
}

/// The last cast whose stream reached a device and didn't play.
pub(crate) struct Undone {
    cast_id: u64,
    title: String,
    /// The profiles that may know what it was.
    shown_to: Arc<HashSet<Uuid>>,
    at: Duration,
}

/// A cast given up before it was heard of ([`Casting::give_up_cast`]).
pub(crate) struct GivenUp {
    profile: Uuid,
    named: Uuid,
    at: Duration,
}

/// A cast asked for, a title's or a channel's, until it plays.
pub(crate) struct AskedFor {
    key: String,
    profile: Uuid,
    /// What its caster calls it ([`Casting::give_up_cast`]).
    named: Option<Uuid>,
    /// A channel, or a change of one.
    channel: bool,
    /// The channel, once it's known: a step's is worked out.
    to: watch::Receiver<Option<Uuid>>,
    /// The keys of the devices the channel moves from.
    pub moves_from: Vec<String>,
    /// Its session, a channel's live one, once it's tuned, or a title's.
    session: Option<Uuid>,
    given_up: CancellationToken,
    ours: CancellationToken,
}

/// Notes a cast from the moment it's asked for until it plays or fails, so
/// a Stop meanwhile finds it.
pub(crate) struct Noted {
    casting: Casting,
    /// Numbered in the order they're asked for.
    pub id: u64,
    /// What its caster calls it ([`Casting::give_up_cast`]).
    pub named: Option<Uuid>,
    /// Its place among the changes on the device, a title's too, as Live TV
    /// has them ([`live::tuning::Watch::asked`]).
    pub zap: Option<u64>,
    /// Cancelled by its caster's Stop, or as its caster's account goes.
    pub given_up: CancellationToken,
    /// Cancelled with `given_up`, and as it gives way to another cast there.
    pub ours: CancellationToken,
    /// It counts from the one asked for before it, still tried, which gives
    /// way as this is tuned, not once this needs its connection or plays.
    pub goes_on: bool,
    to: watch::Sender<Option<Uuid>>,
}

impl Noted {
    pub fn title(casting: &Casting, key: &str, profile: Uuid, named: Option<Uuid>) -> Self {
        Self::note(casting, key, profile, named, false, Vec::new())
    }

    pub fn channel(casting: &Casting, key: &str, profile: Uuid, named: Option<Uuid>, moves_from: Vec<String>) -> Self {
        Self::note(casting, key, profile, named, true, moves_from)
    }

    fn note(
        casting: &Casting,
        key: &str,
        profile: Uuid,
        named: Option<Uuid>,
        channel: bool,
        moves_from: Vec<String>,
    ) -> Self {
        let given_up = CancellationToken::new();
        let ours = given_up.child_token();
        let to = watch::Sender::new(None);
        let mut state = casting.state();
        if state.given_up.iter().any(|g| g.profile == profile && Some(g.named) == named) {
            given_up.cancel();
        }
        state.next_cast += 1;
        let id = state.next_cast;
        let key = key.to_owned();
        let asked = AskedFor {
            key,
            profile,
            named,
            channel,
            to: to.subscribe(),
            moves_from,
            session: None,
            given_up: given_up.clone(),
            ours: ours.clone(),
        };
        state.asked_for.insert(id, asked);
        // In one look with its number: Live TV has them in the same order.
        let zap = casting.inner.tuning.get().map(live::tuning::Tuning::asks);
        Self { casting: casting.clone(), id, named, zap, given_up, ours, goes_on: false, to }
    }

    /// It's the channel `channel`: what a press meanwhile counts from.
    pub fn comes_to(&self, channel: Uuid) {
        self.to.send_replace(Some(channel));
    }

    /// Its session has started: a channel's, tuned, or a title's.
    pub fn started(&self, session: Uuid) {
        if let Some(asked) = self.casting.state().asked_for.get_mut(&self.id) {
            asked.session = Some(session);
        }
    }
}

impl Drop for Noted {
    fn drop(&mut self) {
        self.casting.state().asked_for.remove(&self.id);
    }
}

/// What a cast is asked to play.
#[derive(Debug, Clone, PartialEq)]
pub struct Cast {
    /// What its caster calls it, to give it up by
    /// ([`Casting::give_up_cast`]).
    pub id: Option<Uuid>,
    /// The device's key ([`Found::key`]).
    pub device: String,
    pub work: Uuid,
    /// Left out: the resume point.
    pub start_ms: Option<i64>,
    /// The copy chosen on the work's page; left out, playback chooses.
    pub copy: Option<Uuid>,
    pub audio: Option<i64>,
    pub subtitles: SubtitlesAsked,
    /// The playback session whose queue goes with it: what played on
    /// another device moving here (playback.md#the-queue).
    pub queue_from: Option<Uuid>,
    /// What it's played from (a playlist, say), whose next titles follow
    /// Up next.
    pub from: Option<playback::SourceRef>,
    /// The titles that follow it, put in Up next once it plays: a list
    /// shuffled, say, with none where it has one title. `None`: it isn't
    /// played from such a list.
    pub then: Option<Vec<Uuid>>,
}

/// A cast that plays.
#[derive(Debug, Clone, PartialEq)]
pub struct Started {
    pub session: Uuid,
    pub device: Found,
    pub method: Method,
    /// An AirPlay device plays without the subtitles asked for: no stream
    /// that names them could start.
    pub subtitles_left_out: bool,
}

/// A cast playing, for the account's lists and remotes.
#[derive(Debug, Clone, PartialEq)]
pub struct PlayingCast {
    pub session: Uuid,
    pub device: Found,
    pub profile: Uuid,
    pub work: Uuid,
    pub title: String,
    pub state: Playing,
    pub position_ms: i64,
    pub duration_ms: Option<i64>,
    /// 0 to 100, as a Cast device last said; AirPlay devices keep it.
    pub volume: Option<u8>,
    pub subtitles_left_out: bool,
    /// A Live TV channel, in place of a work.
    pub channel: Option<crate::channels::OnChannel>,
}

/// A cast the server follows.
pub(crate) struct Live {
    /// A running receiver and the number of ordinary controls queued for it.
    pub airplay: Option<(crate::airplay::player::Player, u64)>,
    /// Playback identity to transfer when this TV joins a group.
    pub playback_device: Option<Uuid>,
    pub caster: Caster,
    /// Its number as it was asked for ([`Noted::id`]).
    pub asked: u64,
    /// What its caster calls it.
    pub named: Option<Uuid>,
    pub device: Found,
    pub work: Uuid,
    pub title: String,
    pub duration_ms: Option<i64>,
    pub state: Playing,
    pub position_ms: i64,
    pub volume: Option<u8>,
    pub subtitles_left_out: bool,
    pub commands: Option<mpsc::Sender<Control>>,
    /// Stops the device: casting turned off, a Stop that gives up what its
    /// caster starts there too, a cast that needs its place, or its
    /// caster's account disabled or gone.
    pub stop: CancellationToken,
    /// The household's profiles that may see the work: the device menu
    /// shows it to them only.
    pub shown_to: Arc<HashSet<Uuid>>,
    /// A Live TV channel, in place of a work: its session is a live one.
    pub channel: Option<crate::channels::OnChannel>,
    /// What channel up or down on it last came to, as it played on.
    pub stepped: Stepped,
}

/// Where a remote that only sends commands goes on from.
#[derive(Default)]
pub(crate) struct Stepped {
    /// The step's number as it was asked for, or at first the cast's own.
    pub asked: u64,
    /// The channel the device refused, and whether it was asked for as
    /// channel up.
    pub refused: Option<(bool, Uuid)>,
}

impl Live {
    pub fn playing(&self, session: Uuid) -> PlayingCast {
        PlayingCast {
            session,
            device: self.device.clone(),
            profile: self.caster.profile,
            work: self.work,
            title: self.title.clone(),
            state: self.state,
            position_ms: self.position_ms,
            duration_ms: self.duration_ms,
            volume: self.volume,
            subtitles_left_out: self.subtitles_left_out,
            channel: self.channel.clone(),
        }
    }
}

/// What an AirPlay cast's subtitled playlists are made of, by the
/// session's stream key.
#[derive(Debug, Clone)]
pub(crate) struct Subbed {
    /// Where the device fetches from: `http://` and the server's address.
    pub base: String,
    pub entry: String,
    pub duration_ms: i64,
    pub named: Named,
}

/// Why a try at a cast didn't play.
enum Tried {
    /// The device refused the stream: the basic profile may do.
    Refused,
    /// It didn't start its player, or the stream, in time.
    Failed,
    /// It couldn't be reached, or went away.
    Lost,
    /// A newer cast to the device took its place.
    Superseded,
    /// It wants pairing (again).
    Pairing,
    /// No session started.
    Error(CastError),
}

/// The session a try started, ended should the cast run out of time or be
/// given up. Keep the playback device for a handoff to a group.
struct StartedSession {
    session: Uuid,
    start_ms: i64,
    stream: String,
    device: Uuid,
}

type Startup = Arc<Mutex<Option<StartedSession>>>;

impl State {
    /// The previous cast leaves the menu as soon as its replacement plays.
    pub(crate) fn take_device(&mut self, key: &str, id: u64, ours: CancellationToken) {
        if let Some((_, before)) = self.playing.insert(key.to_owned(), (id, ours)) {
            before.cancel();
        }
        self.sessions.retain(|_, live| live.device.key() != key);
        self.problems.remove(key);
        self.undone.remove(key);
    }
}

/// A try's cast, started.
struct Loaded {
    player: Player,
    events: mpsc::Receiver<Event>,
    played: Played,
    left_out: bool,
    /// What follows it in Up next, as it takes its queue.
    then: Option<playback::ToFollow>,
}

impl Casting {
    /// Casts `cast` as `caster` (casting.md#casting-a-title): playback's
    /// decision with the device's profile, the session loaded into the
    /// device's player. Returns once it plays, within [`CAST_WITHIN`];
    /// then the server follows it until it ends. The cast playing on the
    /// device goes on until this one plays, then ends; a cast that a newer
    /// one replaces while it starts gives way.
    ///
    /// The cast goes on should the caller go away meanwhile: it plays, or
    /// what it started is ended.
    pub async fn cast(&self, caster: Caster, cast: Cast) -> Result<Started, CastError> {
        let asked = Noted::title(self, &cast.device, caster.profile, cast.id);
        self.cast_noted(caster, cast, asked).await
    }

    /// Casts `cast`, `asked` for already.
    pub(crate) async fn cast_noted(&self, caster: Caster, cast: Cast, asked: Noted) -> Result<Started, CastError> {
        let casting = self.clone();
        let given_up = asked.given_up.clone();
        tokio::spawn(async move { casting.cast_here(caster, cast, &asked).await })
            .await
            .unwrap_or(Err(CastError::Failed("casting.failed.stopped")))
            // Whatever else kept it from playing, its caster stopped it.
            .map_err(|err| if given_up.is_cancelled() { CastError::Stopped } else { err })
    }

    /// Stop, from `profile`, where casts of its own to the device of `key`
    /// haven't started: they're given up, however far they got, and what
    /// the profile plays there meanwhile stops, as the channel one of them
    /// was changing from. So does a channel on the devices one of them moves
    /// it from. Whether there were any, given up before even: Stop
    /// pressed again is no Stop of what another profile plays there. Another
    /// profile's casts, starting or playing, are left alone.
    pub(crate) fn stop_asked(&self, key: &str, profile: Uuid) -> bool {
        // In one look: none of them starts to play meanwhile.
        let state = self.state();
        let theirs = || state.asked_for.iter().filter(|(_, a)| a.key == key && a.profile == profile);
        if theirs().next().is_none() {
            return false;
        }
        give_up(&state, key, profile, |_, _| true);
        for (id, asked) in theirs() {
            moved_away(&state, &asked.moves_from, profile, *id);
        }
        true
    }

    /// Gives up the cast `profile` calls `named`, wherever it got: stopped if
    /// it plays, and never started if it's still to come. A Stop may be heard
    /// before the cast it's for: it's kept until that comes, for
    /// [`GIVEN_UP_WITHIN`]. A channel starting stops with the one of the
    /// profile's it's to take the place of, which would else end as a change
    /// that failed. Whatever else plays on the device is left alone.
    pub fn give_up_cast(&self, profile: Uuid, named: Uuid) {
        let now = self.now();
        let mut state = self.state();
        for (id, asked) in &state.asked_for {
            if asked.channel && asked.profile == profile && asked.named == Some(named) {
                give_up(&state, &asked.key, profile, |before, channel| channel && before < *id);
            }
        }
        if give_up_where(&state, |cast| cast.profile == profile && cast.named == Some(named)) {
            return;
        }
        state.given_up.retain(|g| now.saturating_sub(g.at) < GIVEN_UP_WITHIN);
        let theirs = state.given_up.iter().filter(|g| g.profile == profile).count();
        if theirs >= GIVEN_UP_AT_MOST
            && let Some(oldest) = state.given_up.iter().position(|g| g.profile == profile)
        {
            state.given_up.remove(oldest);
        }
        state.given_up.push(GivenUp { profile, named, at: now });
    }

    /// Gives up the titles `profile` is casting to the device of `key`, not
    /// playing yet.
    pub(crate) fn give_up_titles(&self, key: &str, profile: Uuid) {
        give_up(&self.state(), key, profile, |_, channel| !channel);
    }

    /// The channel `channel` that `profile` moves back to the device of
    /// `key`, by the cast `asked`, before it has gone from there: its session.
    /// It plays on, and what it was moving to is given up in the same look, as
    /// is what was asked for here before it.
    /// `None` where it's to be cast again: it stopped, or is about to.
    pub(crate) fn moved_back(&self, key: &str, channel: Uuid, profile: Uuid, asked: &Noted) -> Option<Uuid> {
        let mut state = self.state();
        let AskedFor { moves_from, named, .. } = state.asked_for.get(&asked.id)?;
        let (moves_from, named) = (moves_from.clone(), *named);
        if moves_from.is_empty() || asked.given_up.is_cancelled() || state.pending.contains_key(key) {
            return None;
        }
        let (session, live) = state.sessions.iter_mut().find(|(session, live)| {
            live.device.key() == key
                && live.caster.profile == profile
                && live.channel.as_ref().is_some_and(|c| c.id == channel)
                && !live.stop.is_cancelled()
                && !self.viewer_ended(**session)
        })?;
        // It's this cast's now.
        live.named = named;
        let session = *session;
        overtake(&state, key, profile, asked.id);
        moved_away(&state, &moves_from, profile, asked.id);
        Some(session)
    }

    /// The channel `channel` of `profile`'s, where the device of `key` plays
    /// it and goes on to, for the step `asked` that came round to it: its
    /// session. `None` where the step was given up, the channel stops, or
    /// something else is about to play there, asked for before it too: but a
    /// channel it goes on from, which gives way, where it hasn't reached the
    /// device.
    pub(crate) fn stays_on(
        &self,
        key: &str,
        profile: Uuid,
        channel: Uuid,
        asked: &Noted,
    ) -> Option<(Uuid, crate::channels::OnChannel)> {
        let state = self.state();
        let gives_way = |id: u64, a: &AskedFor| asked.goes_on && id < asked.id && a.profile == profile && a.channel;
        let other = |(id, a): (&u64, &AskedFor)| *id != asked.id && a.key == key && !gives_way(*id, a);
        if state.asked_for.iter().any(other) || asked.given_up.is_cancelled() || state.pending.contains_key(key) {
            return None;
        }
        let on = state.sessions.iter().find_map(|(session, live)| {
            let on = live.channel.as_ref().filter(|on| on.id == channel)?;
            let stays = live.device.key() == key && live.caster.profile == profile && !live.stop.is_cancelled();
            (stays && !self.viewer_ended(*session)).then(|| (*session, on.clone()))
        })?;
        overtake(&state, key, profile, asked.id);
        Some(on)
    }

    /// Whether Live TV has ended the viewer of `session`, which its cast may
    /// not have heard yet.
    pub(crate) fn viewer_ended(&self, session: Uuid) -> bool {
        self.inner.tuning.get().is_some_and(|tuning| tuning.ended_why(session).is_some())
    }

    /// The sessions of `profile`'s casts on the devices of `keys`, still
    /// starting there and asked for before the one numbered `asked`: each with
    /// its device's key, and whether it's a channel's.
    pub(crate) fn starting_on<'a>(
        state: &'a State,
        keys: &'a [String],
        profile: Uuid,
        asked: u64,
    ) -> impl Iterator<Item = (Uuid, &'a str, bool)> + 'a {
        let before = state.asked_for.iter().filter(move |(id, a)| **id < asked && a.profile == profile);
        before.filter(|(_, a)| keys.contains(&a.key)).filter_map(|(_, a)| Some((a.session?, a.key.as_str(), a.channel)))
    }

    /// The sessions of `profile`'s that a cast numbered `asked` takes the place
    /// of on the device of `key`, playing there or still starting.
    pub(crate) fn own_on<'a>(
        state: &'a State,
        key: &'a str,
        profile: Uuid,
        asked: u64,
    ) -> impl Iterator<Item = Uuid> + 'a {
        let playing = state.sessions.iter().filter(move |(_, l)| l.caster.profile == profile && l.device.key() == key);
        playing.map(|(session, _)| *session).chain(earlier(state, key, profile, asked).filter_map(|(_, a)| a.session))
    }

    /// The channels `profile` asked for on the device of `key` before `asked`,
    /// and still tried, give way to it. Ready once their connections are let
    /// go, which a title needn't wait for.
    pub(crate) fn take_connections(
        &self,
        key: &str,
        profile: Uuid,
        asked: &Noted,
    ) -> impl Future<Output = ()> + Send + use<> {
        let mut any = false;
        let plays = {
            let state = self.state();
            for (_, before) in earlier(&state, key, profile, asked.id).filter(|(_, a)| a.channel) {
                before.ours.cancel();
                any = true;
            }
            channels::on_device(&state, key, profile).map(|(session, _)| session)
        };
        let tuning = self.inner.tuning.get().filter(|_| any).zip(asked.zap);
        let gone = tuning.map(|(tuning, zap)| tuning.give_way(profile, menu::target_id(key), zap, plays));
        async move {
            if let Some(gone) = gone {
                gone.await;
            }
        }
    }

    /// Where a remote that only sends commands counts channel up (`forward`)
    /// or down from on the device of `key`, as `profile`, for its press
    /// numbered `asked`: the channel asked for last before it and still tried,
    /// whichever way; else the one the device last refused this way, while the
    /// same one plays on; else `None`, the one playing.
    pub(crate) async fn counts_from(&self, key: &str, profile: Uuid, forward: bool, asked: u64) -> Option<Uuid> {
        loop {
            let mut to = {
                let state = self.state();
                let (_, live) = channels::on_device(&state, key, profile)?;
                // One that gave way to a later one is over, though it may not have heard.
                let tried = earlier(&state, key, profile, asked)
                    .filter(|(id, a)| a.channel && *id > live.stepped.asked && !a.ours.is_cancelled());
                match tried.max_by_key(|(id, _)| *id) {
                    Some((_, last)) => last.to.clone(),
                    None => {
                        let refused = live.stepped.refused.filter(|(way, _)| *way == forward);
                        return refused.map(|(_, channel)| channel);
                    }
                }
            };
            // A press just before may still be working its own out.
            if let Ok(to) = to.wait_for(Option::is_some).await {
                return *to;
            }
            // It ended without one.
        }
    }

    /// Whether `profile` asked for another cast on the device after the one
    /// numbered `asked`, which hasn't played or failed yet: one still tuned
    /// isn't starting there.
    pub(crate) fn asked_after(&self, key: &str, profile: Uuid, asked: u64) -> bool {
        self.state().asked_for.iter().any(|(id, a)| *id > asked && a.profile == profile && a.key == key)
    }

    /// Whether a newer cast than `cast_id` is starting on the device, but
    /// one stopped already.
    pub(crate) fn newer_starting(&self, key: &str, cast_id: u64) -> bool {
        self.state().pending.get(key).is_some_and(|(id, starting)| *id != cast_id && !starting.is_cancelled())
    }

    /// Whether a newer cast than `cast_id` plays on the device.
    pub(crate) fn newer_playing(&self, key: &str, cast_id: u64) -> bool {
        self.state().playing.get(key).is_some_and(|(id, _)| *id != cast_id)
    }

    /// Stops what the cast `cast_id` plays on `device`, leaving the device
    /// as it was before it. Where a newer cast is starting, which may load
    /// in the same player, the stream alone stops, and the player closes
    /// once that one has failed, if it does.
    pub(crate) async fn stop_player(&self, player: Player, device: &Found, cast_id: u64) {
        let key = device.key();
        if !self.newer_starting(&key, cast_id) {
            return player.stop().await;
        }
        self.leave_open(player, device, cast_id).await;
    }

    /// As [`Self::stop_player`], for the cast `asked`, given up as it loaded:
    /// another only asked for there, which this may have given way to, is to
    /// find the player open too.
    pub(crate) async fn stop_loaded(&self, player: Player, device: &Found, cast_id: u64, asked: &Noted) {
        let key = device.key();
        let coming =
            self.state().asked_for.iter().any(|(id, a)| *id != asked.id && a.key == key && !a.ours.is_cancelled());
        if coming {
            self.leave_open(player, device, cast_id).await;
        } else {
            self.stop_player(player, device, cast_id).await;
        }
    }

    async fn leave_open(&self, player: Player, device: &Found, cast_id: u64) {
        let left_open = player.stop_stream().await.map(|session| Launched::Loaded(session.to_owned()));
        player.leave();
        if let Some(launched) = left_open {
            self.close_left_open(device, launched, cast_id, true);
        }
    }

    /// Closes Google's player, however long it takes to open, where the cast
    /// `cast_id`, which ended, left it open on `device`, unless a cast plays
    /// there: a newer one starting, or still tuned, is waited for, which may
    /// never reach the player. One that was `given_up` closes it though an older cast played
    /// there, whose place its stream may have taken; one that failed, only if
    /// the device says that one plays no more. One that had only asked for the
    /// player closes it if it opens to stay empty.
    pub(crate) fn close_left_open(&self, device: &Found, launched: Launched, cast_id: u64, given_up: bool) {
        if matches!(launched, Launched::No | Launched::Own) {
            return;
        }
        let loaded = launched.sent();
        let (casting, key, address) = (self.clone(), device.key(), device.address);
        tokio::spawn(async move {
            let mut settle = tokio::time::interval(SETTLE_EVERY);
            // Also one stopped already: it leaves the player to this. One
            // tuned still, which this gave way to, may load in the player.
            let coming = || {
                let state = casting.state();
                let mut asked = state.asked_for.values().filter(|a| a.key == key);
                state.pending.contains_key(&key) || asked.any(|a| !a.ours.is_cancelled())
            };
            while coming() {
                settle.tick().await;
            }
            // Whether it's this one's to close, and then whether an older cast
            // may play in it.
            let ours = || {
                let state = casting.state();
                match state.playing.get(&key) {
                    _ if state.pending.contains_key(&key) => None,
                    None => Some(false),
                    Some((id, _)) if *id > cast_id || !loaded => None,
                    Some(_) => Some(!given_up),
                }
            };
            if let Some(beside) = ours() {
                crate::googlecast::player::close(address, &launched, beside, || ours().is_some()).await;
            }
        });
    }

    /// Notes that the cast `cast_id`, whose stream reached the device, didn't
    /// play: what the device dropped for it is told so ([`Self::undone_since`]).
    pub(crate) fn note_undone(
        &self,
        state: &mut State,
        key: &str,
        cast_id: u64,
        title: String,
        shown_to: Arc<HashSet<Uuid>>,
    ) {
        state.undone.insert(key.to_owned(), Undone { cast_id, title, shown_to, at: self.now() });
    }

    /// The cast newer than `cast_id` that had just failed on the device, or
    /// has since, as its media ended at `ended_at`: its title, where `profile`
    /// may see it.
    pub(crate) fn undone_since(
        &self,
        key: &str,
        cast_id: u64,
        profile: Uuid,
        ended_at: Duration,
    ) -> Option<Option<String>> {
        let state = self.state();
        let undone =
            state.undone.get(key).filter(|u| u.cast_id > cast_id && ended_at.saturating_sub(u.at) < DROPPED_WITHIN)?;
        Some(undone.shown_to.contains(&profile).then(|| undone.title.clone()))
    }

    /// The device plays the cast `cast_id` on after a newer one failed there:
    /// what ends it later isn't that one's doing.
    pub(crate) fn outlived(&self, state: &mut State, key: &str, cast_id: u64) {
        let now = self.now();
        let outlived = |u: &Undone| u.cast_id > cast_id && now.saturating_sub(u.at) >= KEPT_AFTER;
        if state.undone.get(key).is_some_and(outlived) {
            state.undone.remove(key);
        }
    }

    async fn castable_work(&self, profile: Uuid, id: Uuid) -> Result<catalog::WorkToPlay, CastError> {
        // Within the caster's limits: a work it doesn't see is one that
        // isn't there.
        let limits = self.inner.sees.play_limits(profile).await;
        let work =
            self.inner.catalog.work_to_play(&limits.access, id).await.ok().flatten().ok_or(CastError::NotFound)?;
        if !self.inner.sees.sees(profile, work.id).await {
            return Err(CastError::NotFound);
        }
        if !CASTABLE.contains(&work.kind.as_str()) {
            return Err(CastError::NotCastable);
        }
        Ok(work)
    }

    async fn cast_here(&self, caster: Caster, cast: Cast, asked: &Noted) -> Result<Started, CastError> {
        // Casting turned off from here on, even if on again, gives it up.
        let turned_off = self.state().turned_off;
        // Given up before it was heard of.
        if asked.given_up.is_cancelled() {
            return Err(CastError::Stopped);
        }
        if !self.inner.listening.reachable() {
            return Err(CastError::Unreachable);
        }
        let device = self.device(&cast.device).await?;
        self.count_cast(&cast.device)?;
        let work = self.castable_work(caster.profile, cast.work).await?;
        let base = self.inner.listening.base_url(device.address).ok_or(CastError::Unreachable)?;
        let shown_to = Arc::new(self.shown_to(caster, work.id).await);
        let key = device.key();
        let ours = asked.ours.clone();
        let cast_id = {
            let mut state = self.state();
            if state.casting != Some(true) || state.turned_off != turned_off {
                return Err(CastError::Failed("casting.failed.turnedOff"));
            }
            // Given up, or one asked for later is there already.
            if ours.is_cancelled() {
                return Err(CastError::Superseded);
            }
            overtake(&state, &key, caster.profile, asked.id);
            state.next_cast += 1;
            let id = state.next_cast;
            if let Some((_, before)) = state.pending.insert(key.clone(), (id, ours.clone())) {
                before.cancel();
            }
            let starting = Starting {
                work: work.id,
                title: work.title.clone(),
                shown_to: shown_to.clone(),
                device: device.clone(),
                channel: None,
            };
            state.starting.insert(key.clone(), (id, starting));
            menu::changed(&state, &key);
            id
        };
        tokio::spawn(self.take_connections(&key, caster.profile, asked));
        let started: Startup = Arc::default();
        let launched: Mutex<Launched> = Mutex::default();
        let trying = self.try_models(caster, &cast, &device, &work.title, &base, asked, &started, &launched);
        let tried = match tokio::time::timeout(self.inner.cast_within, trying).await {
            Ok(tried) => tried,
            Err(_) => {
                tracing::warn!("a cast didn't play in time: it is stopped");
                Err(Tried::Failed)
            }
        };
        // A cast that plays is kept under the lock that sees casting is on,
        // and that its caster didn't stop it, so that turning casting off, or
        // Stop, ends this one too; turned off while it started, even if on
        // again, it gives up.
        let (commands, receiver) = mpsc::channel(COMMANDS_AT_MOST);
        let stop = CancellationToken::new();
        let mut stopping = None;
        let (off, given_up);
        let tried = {
            let mut state = self.state();
            if state.pending.get(&key).is_some_and(|(id, _)| *id == cast_id) {
                state.pending.remove(&key);
            }
            if state.starting.get(&key).is_some_and(|(id, _)| *id == cast_id) {
                state.starting.remove(&key);
            }
            off = state.casting != Some(true) || state.turned_off != turned_off;
            // Or it gave way as the device answered: it's to be stopped too.
            given_up = off || asked.given_up.is_cancelled() || tried.is_ok() && ours.is_cancelled();
            match tried {
                Ok(loaded) if given_up => {
                    stopping = Some(loaded.player);
                    menu::changed(&state, &key);
                    Err(Tried::Superseded)
                }
                Ok(mut loaded) => {
                    // It plays: Stop is its follower's from here.
                    state.asked_for.remove(&asked.id);
                    state.take_device(&key, cast_id, ours.clone());
                    let played = &loaded.played;
                    state.sessions.insert(
                        played.session,
                        Live {
                            airplay: None,
                            playback_device: started
                                .lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .as_ref()
                                .map(|s| s.device),
                            caster,
                            asked: asked.id,
                            named: cast.id,
                            device: device.clone(),
                            work: work.id,
                            title: work.title.clone(),
                            duration_ms: played.duration_ms,
                            state: Playing::Buffering,
                            position_ms: played.start_ms,
                            volume: None,
                            subtitles_left_out: loaded.left_out,
                            commands: Some(commands),
                            stop: stop.clone(),
                            shown_to: shown_to.clone(),
                            channel: None,
                            stepped: Stepped::default(),
                        },
                    );
                    // Under this lock, as whoever finds it here may move it on
                    // at once, and its list with it.
                    self.inner.playback.queue_taken(played.session, loaded.then.take());
                    Ok(loaded)
                }
                Err(tried) => {
                    if !given_up && launched.lock().unwrap_or_else(PoisonError::into_inner).sent() {
                        self.note_undone(&mut state, &key, cast_id, work.title.clone(), shown_to.clone());
                    }
                    menu::changed(&state, &key);
                    Err(tried)
                }
            }
        };
        if let Some(player) = stopping {
            self.stop_loaded(player, &device, cast_id, asked).await;
        }
        if tried.is_err() {
            let session = started.lock().unwrap_or_else(PoisonError::into_inner).take();
            if let Some(StartedSession { session, start_ms, stream, .. }) = session {
                self.end_session(caster.profile, session, start_ms).await;
                self.state().subtitled.remove(&stream);
            }
            let launched = launched.lock().unwrap_or_else(PoisonError::into_inner).clone();
            self.close_left_open(&device, launched, cast_id, given_up);
        }
        let Loaded { player, events, played, left_out, .. } = match tried {
            Ok(loaded) => loaded,
            Err(_) if off => return Err(CastError::Failed("casting.failed.turnedOff")),
            Err(Tried::Superseded) => {
                tracing::info!("a cast gave way to a newer one to the same device");
                return Err(CastError::Superseded);
            }
            Err(Tried::Pairing) => return Err(CastError::pairing_needed(&device)),
            Err(Tried::Error(err)) => return Err(err),
            Err(Tried::Refused | Tried::Failed | Tried::Lost) => {
                return Err(CastError::Failed("casting.failed.didntPlay"));
            }
        };
        if cast.then.is_some() {
            // The limits may have changed since the titles were read: what's no
            // longer seen is hidden before anyone is told.
            let _ = self.inner.playback.queue_held(played.session).await;
        }
        self.inner.playback.queue_changed(played.session);
        tracing::info!("a work is cast to a device ({:?})", device.protocol);
        let following = Following {
            casting: self.clone(),
            caster,
            session: played.session,
            key: played.key.clone(),
            device: device.clone(),
            duration_ms: played.duration_ms,
            start_ms: played.start_ms,
            cast_id,
        };
        tokio::spawn(following.follow(player, events, receiver, ours, stop));
        // Said once it has its queue, to be shown with it.
        menu::changed(&self.state(), &key);
        Ok(Started { session: played.session, device, method: played.method, subtitles_left_out: left_out })
    }

    /// Whether the title `cast` starts a list with plays on its device
    /// already, for the same profile: it plays on from where it is, paused
    /// or not, and only what follows it changes (playback.md#the-queue), as
    /// the web client's player has it. A place, a copy or tracks chosen, and
    /// something else starting there, which takes the device next, want a
    /// cast of its own. As `asked`, a channel still tuned there gives way to it.
    pub(crate) async fn plays_on(&self, caster: Caster, cast: &Cast, asked: &Noted) -> Result<bool, CastError> {
        // Shuffle's start, 0, is where its first title begins, not a place chosen.
        let chosen = cast.start_ms.is_some_and(|at| at > 0)
            || cast.copy.is_some()
            || cast.audio.is_some()
            || cast.subtitles != SubtitlesAsked::Unasked
            || cast.queue_from.is_some();
        let Some(then) = cast.then.as_ref().filter(|_| !chosen) else { return Ok(false) };
        let playing = self.title_on(&cast.device, caster.profile).and_then(|session| {
            let state = self.state();
            let live = state.sessions.get(&session).filter(|live| live.work == cast.work)?;
            let commands = live.commands.clone()?;
            (!state.pending.contains_key(&cast.device)).then(|| (session, live.device.clone(), commands))
        });
        let Some((session, device, commands)) = playing else { return Ok(false) };
        // Within its caster's limits, as anything it queues.
        let changer = playback::Changer::Own { device: device.name };
        match self.inner.playback.queue_then(session, &changer, then).await {
            Ok(_) => {}
            // It ended meanwhile.
            Err(QueueError::NotFound | QueueError::Gone) => return Ok(false),
            Err(err) => return Err(queue_error(err)),
        }
        // Asked whatever it last said, as it may have been paused since.
        // Every place free again, it was read: not left as the cast ended,
        // which is then cast again.
        if commands.send(Control::Play).await.is_err() || commands.reserve_many(commands.max_capacity()).await.is_err()
        {
            return Ok(false);
        }
        {
            let state = self.state();
            // A channel reached the device meanwhile, in its place.
            if state.pending.contains_key(&cast.device) || !state.sessions.contains_key(&session) {
                return Ok(false);
            }
            overtake(&state, &cast.device, caster.profile, asked.id);
        }
        tokio::spawn(self.take_connections(&cast.device, caster.profile, asked));
        Ok(true)
    }

    /// The household's profiles that may see `work`: the caster, who was
    /// let cast it, and the others the rule lets.
    async fn shown_to(&self, caster: Caster, work: Uuid) -> HashSet<Uuid> {
        let household = store::household(&self.inner.db).await.unwrap_or_else(|err| {
            tracing::warn!("the household's profiles couldn't be read: {err}");
            Vec::new()
        });
        let others: Vec<Uuid> = household.into_iter().filter(|p| *p != caster.profile).collect();
        let seen = futures_util::future::join_all(others.iter().map(|p| self.inner.sees.sees(*p, work))).await;
        let mut shown_to: HashSet<Uuid> =
            others.into_iter().zip(seen).filter(|(_, sees)| *sees).map(|(p, _)| p).collect();
        shown_to.insert(caster.profile);
        shown_to
    }

    /// The session `profile` casts to the device now, a title not a channel.
    fn title_on(&self, device: &str, profile: Uuid) -> Option<Uuid> {
        let state = self.state();
        state
            .sessions
            .iter()
            .find(|(_, live)| live.device.key() == device && live.caster.profile == profile && live.channel.is_none())
            .map(|(session, _)| *session)
    }

    /// Tries the device's own profile, then its kind's basic one should it
    /// refuse the stream, remembering its model when the basic one plays;
    /// or should its own have no stream for the copy (sound alone comes in
    /// MPEG-TS, which only the basic one takes).
    #[allow(clippy::too_many_arguments)]
    async fn try_models(
        &self,
        caster: Caster,
        cast: &Cast,
        device: &Found,
        title: &str,
        base: &str,
        asked: &Noted,
        started: &Startup,
        launched: &Mutex<Launched>,
    ) -> Result<Loaded, Tried> {
        let asking = async {
            Ok(match device.protocol {
                Protocol::Cast => {
                    let hardware = self.hardware(device).await;
                    (
                        profiles::cast_model(device.model.as_deref(), hardware.as_ref()),
                        crate::googlecast::setup::identity(device.model.as_deref(), hardware.as_ref()),
                    )
                }
                Protocol::AirPlay => {
                    self.airplay_ready(device).await?;
                    (profiles::airplay_model(device.model.as_deref()), device.model.clone())
                }
            })
        };
        // Given up at once, however long the device takes to answer.
        let (model, identity) = tokio::select! {
            biased;
            () = asked.ours.cancelled() => return Err(Tried::Superseded),
            answer = asking => answer?,
        };
        let basic = Model::basic(device.protocol);
        let refused = identity.as_ref().is_some_and(|i| self.state().refused.contains(i));
        let first = if refused { basic } else { model };
        // Before the first try, which may end it to make room.
        let carries = self.title_on(&device.key(), caster.profile);
        let attempt = Attempt { casting: self, caster, cast, device, title, base, asked, started, launched, carries };
        match attempt.play(first).await {
            Err(Tried::Refused) if first != basic => {
                tracing::info!("a device refused its stream: it is sent the basic one");
                let played = attempt.play(basic).await;
                if played.is_ok()
                    && let Some(identity) = identity
                {
                    let mut state = self.state();
                    if state.refused.len() < KNOWN_AT_MOST {
                        state.refused.insert(identity);
                    }
                }
                played
            }
            Err(Tried::Error(CastError::NotCastable)) if first != basic => attempt.play(basic).await,
            played => played,
        }
    }

    /// What a Cast device's setup API says, asked the first time it is cast
    /// to, and again later when it didn't answer.
    async fn hardware(&self, device: &Found) -> Option<crate::googlecast::setup::Hardware> {
        let key = device.key();
        let now = self.now();
        if let Some((answer, at)) = self.state().hardware.get(&key)
            && (answer.is_some() || now.saturating_sub(*at) < crate::ASK_SETUP_AGAIN)
        {
            return answer.clone();
        }
        let setup = SocketAddr::new(device.address.ip(), self.inner.setup_port);
        let answer = crate::googlecast::setup::ask(setup, crate::googlecast::setup::ASK_WITHIN).await;
        let mut state = self.state();
        if state.hardware.len() < KNOWN_AT_MOST || state.hardware.contains_key(&key) {
            state.hardware.insert(key, (answer.clone(), now));
        }
        answer
    }

    /// Whether the server may play on an AirPlay device: paired, or open
    /// to everyone on the network (a transient pairing).
    async fn airplay_ready(&self, device: &Found) -> Result<(), Tried> {
        #[cfg(feature = "test-util")]
        if self.inner.fake_receiver.get().is_some() {
            return Ok(());
        }
        let key = device.key();
        if self.state().open.contains(&key) {
            return Ok(());
        }
        let paired = store::pairing(&self.inner.db, &self.inner.sealer, &device.id)
            .await
            .map_err(|err| Tried::Error(err.into()))?;
        if paired.is_some() {
            return Ok(());
        }
        let mut channel = Channel::connect(device.address).await.map_err(|_| Tried::Lost)?;
        match pairing::transient(&mut channel, self.random32()).await {
            Ok(_) => {
                let mut state = self.state();
                if state.open.len() < KNOWN_AT_MOST {
                    state.open.insert(key);
                }
                Ok(())
            }
            Err(Failed::WantsPin | Failed::WrongPin) => Err(Tried::Pairing),
            Err(err) => {
                tracing::warn!("couldn't pair with an AirPlay device: {err}");
                Err(Tried::Lost)
            }
        }
    }

    fn random32(&self) -> [u8; 32] {
        let mut random = [0u8; 32];
        self.inner.context.random().fill(&mut random);
        random
    }

    /// Whether the server may play on an AirPlay device, as a cast's error.
    pub(crate) async fn airplay_may_play(&self, device: &Found) -> Result<(), CastError> {
        self.airplay_ready(device).await.map_err(|tried| match tried {
            Tried::Pairing => CastError::pairing_needed(device),
            Tried::Error(err) => err,
            _ => CastError::Failed("casting.failed.noAnswer"),
        })
    }

    /// Connects to the device, its player not started yet.
    pub(crate) async fn connect(&self, device: &Found) -> Result<Connected, Failure> {
        match device.protocol {
            Protocol::Cast => match crate::googlecast::connection::Connection::connect(device.address).await {
                Ok((connection, incoming)) => Ok(Connected::Cast(connection, incoming)),
                Err(err) => {
                    tracing::warn!("couldn't connect to a Cast device: {err}");
                    Err(Failure::Lost)
                }
            },
            Protocol::AirPlay => self.connect_airplay(device, false).await.map(|s| Connected::AirPlay(Box::new(s))),
        }
    }

    /// Connects to an AirPlay device, paired or transiently, and sets up a
    /// session to play in.
    async fn connect_airplay(
        &self,
        device: &Found,
        synchronized: bool,
    ) -> Result<Session<tokio::net::TcpStream>, Failure> {
        let key = device.key();
        let paired = store::pairing(&self.inner.db, &self.inner.sealer, &device.id).await.ok().flatten();
        if synchronized && paired.is_none() && !self.state().open.contains(&key) {
            return Err(Failure::NeedsPairing);
        }
        let mut channel = Channel::connect(device.address).await.map_err(|_| Failure::Lost)?;
        let secret = match &paired {
            Some(paired) => pairing::verify(&mut channel, &self.inner.identity, &paired.public_key).await,
            None => pairing::transient(&mut channel, self.random32()).await,
        };
        match &secret {
            // Unpaired on the device, which proved who it is first.
            Err(Failed::Forgotten) => {
                let _ = self.forget_pairing(&device.id).await;
            }
            // Open to everyone before, it wants a PIN now.
            Err(Failed::WantsPin | Failed::WrongPin) if paired.is_none() => {
                let mut state = self.state();
                state.open.remove(&key);
                state.timings.forget(&key);
            }
            _ => {}
        }
        let secret = secret.map_err(|err| {
            tracing::warn!("couldn't pair with an AirPlay device: {err}");
            failure(err, paired.is_some())
        })?;
        channel.encrypt(&secret, Keyed::Control);
        match Session::open(channel, &secret, device.address.ip(), &self.inner.identity.id, self.inner.context.clone())
            .await
        {
            Ok(session) => Ok(session),
            Err(err) => {
                tracing::warn!("couldn't set up a session with an AirPlay device: {err}");
                Err(setup_failure(err, synchronized))
            }
        }
    }

    /// Ends `session` of `profile` where it is: progress kept as a report
    /// that it stopped would keep it.
    async fn end_session(&self, profile: Uuid, session: Uuid, position_ms: i64) {
        let report = Report { position_ms, state: PlayState::Stopped, measures: Default::default(), touched: false };
        let _ = self.inner.playback.report(profile, session, report).await;
    }

    /// Ends the cast playing on the device of `key`, a film's session or a
    /// channel's viewer, where that makes room for a new one that reached
    /// `limit`: its session is among those of the caster's `holding` it, or
    /// is another profile's that converts there, as a cast takes the device
    /// over from whoever cast to it. Whether it did.
    pub(crate) async fn make_room(&self, key: &str, limit: Limit, holding: &[Uuid]) -> bool {
        let old = {
            let state = self.state();
            state.sessions.iter().find(|(_, live)| live.device.key() == key).map(|(id, live)| {
                (*id, live.caster.profile, live.position_ms, live.channel.is_some(), live.stop.clone())
            })
        };
        let Some((session, profile, position_ms, channel, stop)) = old else { return false };
        let tuning = self.inner.tuning.get();
        if !(holding.contains(&session) || self.inner.playback.frees_a_conversion(session, limit))
            || channel && tuning.is_none()
        {
            return false;
        }
        // The device stops what it played (`stop`): should the new cast not
        // play, no one could stop it there any more.
        match tuning {
            // A channel's viewer, ended now so the limit has room.
            Some(tuning) if channel => {
                stop.cancel();
                tuning.replaced(profile, session);
            }
            // The try that makes room carries its play on, when it's of
            // the same title: said before its follower ends it.
            _ => {
                self.inner.playback.gives_way(profile, session);
                stop.cancel();
                self.end_session(profile, session, position_ms).await;
            }
        }
        true
    }
}

/// What `profile` asked for on the device of `key` before the cast `asked`,
/// and is still to play there, gives way to it: it never plays, however long
/// it takes to be tuned or read.
pub(crate) fn overtake(state: &State, key: &str, profile: Uuid, asked: u64) {
    for (_, before) in earlier(state, key, profile, asked) {
        before.ours.cancel();
    }
}

/// What `profile` asked for on the device of `key` before the cast `asked`,
/// and hasn't played or failed yet, with its number.
fn earlier<'a>(
    state: &'a State,
    key: &'a str,
    profile: Uuid,
    asked: u64,
) -> impl Iterator<Item = (u64, &'a AskedFor)> + 'a {
    let before = state.asked_for.iter().filter(move |(id, a)| **id < asked && a.profile == profile && a.key == key);
    before.map(|(id, a)| (*id, a))
}

/// Gives up what `profile` has on the device of `key`, playing or still
/// asked for: the casts that `which` takes, by their number as they were
/// asked for and whether they're a channel's.
fn give_up(state: &State, key: &str, profile: Uuid, which: impl Fn(u64, bool) -> bool) {
    give_up_where(state, |cast| cast.key == key && cast.profile == profile && which(cast.asked, cast.channel));
}

/// Gives up what the profiles of `gone` have on every device, playing or
/// still asked for.
pub(crate) fn give_up_all(state: &State, gone: &HashSet<Uuid>) {
    give_up_where(state, |cast| gone.contains(&cast.profile));
}

/// The profiles with a cast that plays or is still asked for.
pub(crate) fn casters(state: &State) -> HashSet<Uuid> {
    let playing = state.sessions.values().map(|live| live.caster.profile);
    playing.chain(state.asked_for.values().map(|asked| asked.profile)).collect()
}

/// A cast that plays or is still asked for, as those to give up are chosen.
struct Given<'a> {
    /// Its device's key.
    key: &'a str,
    /// Its caster's.
    profile: Uuid,
    /// What its client calls it.
    named: Option<Uuid>,
    /// Its number, as it was asked for.
    asked: u64,
    /// It's a channel's.
    channel: bool,
}

/// Gives up the casts, playing or still asked for, that `which` takes.
/// Whether there were any.
fn give_up_where(state: &State, which: impl Fn(Given) -> bool) -> bool {
    let mut any = false;
    let mut give_up = |given: Given, stop: &CancellationToken| {
        if which(given) {
            stop.cancel();
            any = true;
        }
    };
    // What plays first, so it's stopped before its change is over, not told
    // that its change failed.
    for live in state.sessions.values() {
        let (key, profile) = (&live.device.key(), live.caster.profile);
        let (named, asked, channel) = (live.named, live.asked, live.channel.is_some());
        give_up(Given { key, profile, named, asked, channel }, &live.stop);
    }
    for (id, asked) in &state.asked_for {
        let (key, profile, named, channel) = (&asked.key, asked.profile, asked.named, asked.channel);
        give_up(Given { key, profile, named, asked: *id, channel }, &asked.given_up);
    }
    any
}

/// A channel of `profile`'s that was on the devices of `keys` isn't to play
/// there any more: the channels the profile had asked for there before the
/// cast that moves it, numbered `moved`, stop, or are given up.
pub(crate) fn moved_away(state: &State, keys: &[String], profile: Uuid, moved: u64) {
    for key in keys {
        give_up(state, key, profile, |asked, channel| channel && asked < moved);
    }
}

/// Pairing succeeded, but a waking TV's event port may not be listening
/// yet. A protocol refusal or an invalid response is final.
fn setup_failure(error: std::io::Error, synchronized: bool) -> Failure {
    use std::io::ErrorKind::*;
    if synchronized
        && matches!(
            error.kind(),
            TimedOut | ConnectionRefused | ConnectionReset | ConnectionAborted | BrokenPipe | UnexpectedEof
        )
    {
        Failure::Lost
    } else {
        Failure::NotStarted(error.to_string())
    }
}

/// Why a cast to a device can't play, when connecting to it failed with
/// `err`, `paired` or transiently.
fn failure(err: Failed, paired: bool) -> Failure {
    match err {
        Failed::Io(_) => Failure::Lost,
        // A device that signs with another key keeps its pairing, since
        // nothing proved it the same device: a new pairing replaces it.
        Failed::Forgotten | Failed::OtherKey => Failure::NeedsPairing,
        Failed::WantsPin | Failed::WrongPin if !paired => Failure::NeedsPairing,
        other => Failure::NotStarted(other.to_string()),
    }
}

/// A cast's tries, each with one model's profile.
struct Attempt<'a> {
    casting: &'a Casting,
    caster: Caster,
    cast: &'a Cast,
    device: &'a Found,
    title: &'a str,
    base: &'a str,
    asked: &'a Noted,
    started: &'a Startup,
    launched: &'a Mutex<Launched>,
    /// The session whose play every try carries on, and whose queue the one
    /// that plays takes over, unless one was moved here: what the caster's
    /// profile played on the device as the cast was asked for.
    carries: Option<Uuid>,
}

impl Attempt<'_> {
    async fn play(&self, model: Model) -> Result<Loaded, Tried> {
        if self.asked.ours.is_cancelled() {
            return Err(Tried::Superseded);
        }
        let (played, left_out) = self.start_session(model).await?;
        let session = played.session;
        let start_ms = played.start_ms;
        let key = played.key.clone();
        let load = self.load(model, played, left_out);
        let mut load = std::pin::pin!(load);
        let mut starting = tokio::time::interval(STARTING_EVERY);
        starting.reset();
        let loaded = loop {
            tokio::select! {
                biased;
                () = self.asked.ours.cancelled() => break Err(Tried::Superseded),
                loaded = &mut load => break loaded,
                _ = starting.tick() => {
                    let report = Report { position_ms: start_ms, state: PlayState::Buffering, measures: Default::default(), touched: false };
                    let _ = self.casting.inner.playback.report(self.caster.profile, session, report).await;
                }
            }
        };
        if loaded.is_err() {
            // Ended before it is forgotten, should the cast be given up
            // meanwhile.
            self.casting.end_session(self.caster.profile, session, start_ms).await;
            self.casting.state().subtitled.remove(&key);
            self.started.lock().unwrap_or_else(PoisonError::into_inner).take();
        }
        loaded
    }

    /// Starts the session as playback decides it for `model`. An AirPlay
    /// device shows text subtitles only from a stream's playlist: a file
    /// played as it is with subtitles beside is asked again as a stream,
    /// and played without them when no stream can start.
    async fn start_session(&self, model: Model) -> Result<(Played, bool), Tried> {
        let first = self.ask(model, None, self.cast.subtitles).await?;
        let beside = first.subtitles.as_ref().is_some_and(|s| s.delivery == Delivery::Beside);
        if self.device.protocol != Protocol::AirPlay || first.method.is_stream() || !beside {
            return Ok((first, false));
        }
        self.casting.end_session(self.caster.profile, first.session, first.start_ms).await;
        let start_ms = Some(first.start_ms);
        match self.ask_at(model, Some(Asked::Stream), self.cast.subtitles, start_ms).await {
            Ok(played) => Ok((played, false)),
            Err(Tried::Error(_)) => {
                tracing::info!("an AirPlay cast's subtitles need a stream that couldn't start: it plays without them");
                Ok((self.ask_at(model, None, SubtitlesAsked::Off, start_ms).await?, true))
            }
            Err(tried) => Err(tried),
        }
    }

    async fn ask(&self, model: Model, asked: Option<Asked>, subtitles: SubtitlesAsked) -> Result<Played, Tried> {
        self.ask_at(model, asked, subtitles, self.cast.start_ms).await
    }

    async fn ask_at(
        &self,
        model: Model,
        asked: Option<Asked>,
        subtitles: SubtitlesAsked,
        start_ms: Option<i64>,
    ) -> Result<Played, Tried> {
        let request = self.request(model, asked, subtitles, start_ms).await;
        // A device of its own for each try: playback ends a device's last
        // session as its next starts, and the cast playing on the device
        // goes on until this one plays.
        let who = Who { profile: self.caster.profile, device: self.casting.inner.context.new_id() };
        let playback = &self.casting.inner.playback;
        self.describe(who).await;
        // What plays on the device gives way, then what moves there: a limit
        // may need both, each once.
        let (mut made_room, mut moved) = (false, false);
        let played = loop {
            match playback.play(who, request.clone()).await {
                // Nothing ends for one given up meanwhile.
                Err(PlayError::LimitReached { .. }) if self.asked.ours.is_cancelled() => return Err(Tried::Superseded),
                Err(PlayError::LimitReached { limit, sessions }) => {
                    if !made_room && self.casting.make_room(&self.device.key(), limit, &sessions).await {
                        made_room = true;
                    } else if !moved && self.ends_what_moves(limit, &sessions).await {
                        moved = true;
                    } else {
                        break Err(PlayError::LimitReached { limit, sessions });
                    }
                }
                played => break played,
            }
        };
        let played = played.map_err(|err| Tried::Error(play_error(err)))?;
        self.asked.started(played.session);
        // Known at once, to be ended should the cast be given up.
        *self.started.lock().unwrap_or_else(PoisonError::into_inner) = Some(StartedSession {
            session: played.session,
            start_ms: played.start_ms,
            stream: played.key.clone(),
            device: who.device,
        });
        Ok(played)
    }

    async fn request(
        &self,
        model: Model,
        asked: Option<Asked>,
        subtitles: SubtitlesAsked,
        start_ms: Option<i64>,
    ) -> PlayRequest {
        PlayRequest {
            no_copy: playback::NoCopy::default(),
            work: self.cast.work,
            copy: self.cast.copy,
            profile: model.profile(),
            start_ms,
            audio: self.cast.audio,
            asked,
            replaces: None,
            keep_previous: false,
            // The same title sent again to the device it plays on is the
            // same play in History, as a session replacing it on one
            // device would be; a try that never plays gives it back.
            carries: self.carries,
            quality: None,
            choose_quality: false,
            address: Some(self.device.address.ip()),
            subtitles,
            choose_subtitles: false,
            direct_only: false,
            limits: self.casting.inner.sees.play_limits(self.caster.profile).await,
            client: playback::Client {
                kind: match self.device.protocol {
                    crate::devices::Protocol::AirPlay => playback::ClientKind::AirPlay,
                    crate::devices::Protocol::Cast => playback::ClientKind::Cast,
                },
                device: self.device.name.clone(),
                account_device: None,
                app: None,
                user_agent: None,
                path_home: None,
                cast_by: Some(self.caster.profile),
                sign_in: None,
            },
            // The queue moved here, else the one of what the caster's
            // profile plays on the device: each try is a device of its own
            // to playback, and the queue goes with the one that plays. A
            // cast refused in every stream leaves it where it was.
            queued: playback::Queued {
                queue_from: self.cast.queue_from.or(self.carries),
                once_plays: true,
                from: self.cast.from,
                ..playback::Queued::default()
            },
        }
    }

    async fn describe(&self, who: Who) {
        let playback = &self.casting.inner.playback;
        // Named for History as the device's owner named it.
        let about = playback::DeviceAbout {
            kind: match self.device.protocol {
                Protocol::Cast => playback::DeviceKind::Cast,
                Protocol::AirPlay => playback::DeviceKind::Airplay,
            },
            name: self.device.name.clone(),
            app: match self.device.protocol {
                Protocol::Cast => "Google Cast",
                Protocol::AirPlay => "AirPlay",
            }
            .to_owned(),
            version: String::new(),
        };
        if let Err(err) = playback.describe_device(who, &about).await {
            tracing::warn!("a cast device can't be named for History: {err}");
        }
    }

    /// Ends what moves here, where that makes room for it past `limit`: the
    /// caster's own session the cast names, which plays on otherwise until
    /// this plays. Its place is the one the cast starts from. Whether it did.
    async fn ends_what_moves(&self, limit: Limit, holding: &[Uuid]) -> bool {
        let playback = &self.casting.inner.playback;
        let (Some(moving), Some(at)) = (self.cast.queue_from, self.cast.start_ms) else { return false };
        // A limit names the caster's own sessions alone.
        if !holding.contains(&moving) || limit != Limit::Streams && !playback.frees_a_conversion(moving, limit) {
            return false;
        }
        self.casting.end_session(self.caster.profile, moving, at).await;
        true
    }

    fn media(&self, model: Model, played: &Played, mut left_out: bool) -> (Media, bool) {
        let (device, base) = (self.device, self.base);
        let stream = format!("{base}/api/v1/streams/{}/", played.key);
        let shown = played.subtitles.as_ref().filter(|s| s.delivery == Delivery::Beside && s.file.is_some());
        let named = shown.map(|s| {
            played
                .subtitle_tracks
                .iter()
                .find(|t| t.index == s.track)
                .map_or_else(|| Named { name: "Subtitles".to_owned(), language: None }, Named::of)
        });
        let (url, subtitle) = match (&named, device.protocol) {
            (Some(named), Protocol::AirPlay) if played.method.is_stream() => {
                let subbed = Subbed {
                    base: base.to_owned(),
                    entry: played.entry.clone(),
                    duration_ms: played.duration_ms.unwrap_or(0),
                    named: named.clone(),
                };
                let mut state = self.casting.state();
                if state.subtitled.len() < KNOWN_AT_MOST {
                    state.subtitled.insert(played.key.clone(), subbed);
                    (format!("{base}/api/v1/cast/streams/{}/subtitled.m3u8", played.key), None)
                } else {
                    left_out = true;
                    (format!("{stream}{}", played.entry), None)
                }
            }
            (Some(named), Protocol::Cast) => {
                let file = shown.and_then(|s| s.file).unwrap_or(playback::SUBTITLES_FILE);
                let subtitle = Subtitle {
                    url: format!("{stream}{file}"),
                    language: named.language.clone(),
                    name: named.name.clone(),
                };
                (format!("{stream}{}", played.entry), Some(subtitle))
            }
            _ => (format!("{stream}{}", played.entry), None),
        };
        let content_type = if played.method.is_stream() { "application/x-mpegurl" } else { file_type(&played.entry) };
        let media = Media {
            url,
            content_type: content_type.to_owned(),
            start_ms: played.start_ms,
            title: self.title.to_owned(),
            subtitle,
            fmp4: played.method.is_stream() && model.fmp4(),
            live: false,
        };
        (media, left_out)
    }

    /// Loads the session into the device's player.
    async fn load(&self, model: Model, played: Played, left_out: bool) -> Result<Loaded, Tried> {
        let device = self.device;
        let (media, left_out) = self.media(model, &played, left_out);
        // Read before it plays: nothing waits between that and its being listed.
        let then = match &self.cast.then {
            Some(then) => {
                let read = self.casting.inner.playback.queue_to_take(played.session, &device.name, then).await;
                read.inspect_err(|err| tracing::debug!("titles after the one cast aren't queued: {err}")).ok()
            }
            None => None,
        };
        #[cfg(feature = "test-util")]
        if let Some(screens) = self.casting.inner.fake_receiver.get() {
            if device.protocol != Protocol::AirPlay || !device.address.ip().is_loopback() {
                return Err(Tried::Lost);
            }
            let air = screens.open(self.casting.inner.context.clone(), device, false);
            let (player, events) = air.start(&media).await.map_err(|_| Tried::Failed)?;
            return Ok(Loaded { player: Player::AirPlay(player), events, played, left_out, then });
        }
        let started = match self.casting.connect(device).await {
            Ok(connected) => connected.start(&media, self.launched).await,
            Err(failure) => Err(failure),
        };
        match started {
            Ok((player, events)) => Ok(Loaded { player, events, played, left_out, then }),
            Err(failure) => {
                tracing::warn!("a cast didn't start: {failure:?}");
                Err(match failure {
                    Failure::Refused(_) => Tried::Refused,
                    Failure::NotStarted(_) => Tried::Failed,
                    Failure::Lost => Tried::Lost,
                    Failure::NeedsPairing => Tried::Pairing,
                })
            }
        }
    }
}

/// The type a file played as it is is sent with.
fn file_type(name: &str) -> &'static str {
    match name.rsplit('.').next().map(str::to_ascii_lowercase).as_deref() {
        Some("mov") => "video/quicktime",
        Some("webm") => "video/webm",
        Some("mkv") => "video/x-matroska",
        _ => "video/mp4",
    }
}

fn queue_error(err: QueueError) -> CastError {
    match err {
        QueueError::TooMany => CastError::TooMany(Duration::from_secs(1)),
        QueueError::LimitsUnreadable(_) => CastError::Failed("casting.failed.limitsUnreadable"),
        err => {
            tracing::warn!("a list can't follow the title a device plays: {err}");
            CastError::Failed("casting.failed.catalogUnreadable")
        }
    }
}

fn play_error(err: PlayError) -> CastError {
    match err {
        PlayError::NotFound | PlayError::Gone => CastError::NotFound,
        PlayError::NotPlayable(_) => CastError::NotCastable,
        PlayError::TooMany => CastError::TooMany(Duration::from_secs(1)),
        PlayError::Unavailable(playback::Unplayable::LimitsUnreadable) => {
            CastError::Failed("casting.failed.limitsUnreadable")
        }
        PlayError::Unavailable(_) => CastError::Failed("casting.failed.cantPlayNow"),
        PlayError::LimitReached { limit: playback::Limit::NoConversion, .. } => {
            CastError::Failed("casting.failed.noConversion")
        }
        PlayError::LimitReached { .. } => CastError::Failed("casting.failed.streamsInUse"),
        PlayError::Catalog(_) => CastError::Failed("casting.failed.catalogUnreadable"),
    }
}

/// Follows a cast until it ends: its progress reported, commands passed on,
/// and the device stopped when the session ends in Bosh.
struct Following {
    casting: Casting,
    caster: Caster,
    session: Uuid,
    /// The stream's key, which its subtitled playlists answer for.
    key: String,
    device: Found,
    duration_ms: Option<i64>,
    start_ms: i64,
    cast_id: u64,
}

impl Following {
    async fn follow(
        self,
        player: Player,
        mut events: mpsc::Receiver<Event>,
        mut commands: mpsc::Receiver<Control>,
        superseded: CancellationToken,
        stop: CancellationToken,
    ) {
        let Following { casting, caster, session, key, device, duration_ms, start_ms, cast_id } = self;
        let end = duration_ms.filter(|d| *d > 0).unwrap_or(i64::MAX);
        if let Player::AirPlay(air) = &player
            && device.group_tv()
            && let Some(live) = casting.state().sessions.get_mut(&session)
        {
            live.airplay = Some((air.clone(), 0));
        }
        let mut ask = tokio::time::interval(ASK_EVERY);
        player.ask_volume().await;
        // A cast that ends before the device says where it is keeps the
        // place it started at.
        let mut last = start_ms;
        // Whether playback still has the session: it ends it when stopped
        // from elsewhere.
        let mut gone = false;
        // Commands stop once the cast is no longer the device's.
        let mut commanded = true;
        let ended = loop {
            tokio::select! {
                biased;
                () = superseded.cancelled() => {
                    // Another cast took the device: it plays on.
                    player.leave();
                    break None;
                }
                () = stop.cancelled() => {
                    casting.stop_player(player, &device, cast_id).await;
                    break Some(Ended::Stopped);
                }
                event = events.recv() => match event {
                    Some(Event::Status { state: playing, position_ms }) => {
                        last = position_ms.clamp(0, end);
                        let report_state = match playing {
                            Playing::Playing => PlayState::Playing,
                            Playing::Paused => PlayState::Paused,
                            Playing::Buffering => PlayState::Buffering,
                        };
                        {
                            let mut state = casting.state();
                            if let Some(live) = state.sessions.get_mut(&session) {
                                live.state = playing;
                                live.position_ms = last;
                            }
                            menu::changed(&state, &device.key());
                        }
                        let report = Report { position_ms: last, state: report_state, measures: Default::default(), touched: false };
                        if let Err(PlayError::NotFound | PlayError::Gone) =
                            casting.inner.playback.report(caster.profile, session, report).await
                        {
                            // Stopped in Bosh: the device stops at once.
                            gone = true;
                            casting.stop_player(player, &device, cast_id).await;
                            break None;
                        }
                    }
                    Some(Event::Volume(percent)) => {
                        let mut state = casting.state();
                        if let Some(live) = state.sessions.get_mut(&session) {
                            live.volume = Some(percent);
                        }
                        menu::changed(&state, &device.key());
                    }
                    Some(Event::Ended(ended)) => break Some(ended),
                    None => break Some(Ended::Lost),
                },
                command = commands.recv(), if commanded => match command {
                    Some(Control::Play) => { player.play().await; }
                    Some(Control::Pause) => { player.pause().await; }
                    Some(Control::Seek(at)) => { player.seek(at.clamp(0, end)).await; }
                    Some(Control::Volume(percent)) => { player.set_volume(percent.min(100)).await; }
                    Some(Control::Stop) => {
                        casting.stop_player(player, &device, cast_id).await;
                        break Some(Ended::Stopped);
                    }
                    None => commanded = false,
                },
                _ = ask.tick() => {
                    player.status().await;
                }
            }
        };
        // What's sent from here on is refused, and so known not to be done.
        commands.close();
        let position = match ended {
            Some(Ended::Finished) => duration_ms.unwrap_or(last),
            // During attachment, measurements go to the group and the
            // live cast. The last ordinary status can be hours old.
            _ => casting.state().sessions.get(&session).map_or(last, |live| live.position_ms),
        };
        // Its place is kept however it ended, unless it ended in Bosh.
        if !gone {
            casting.end_session(caster.profile, session, position).await;
        }
        let mut state = casting.state();
        state.sessions.remove(&session);
        state.synchronized.remove(&cast_id);
        menu::changed(&state, &device.key());
        state.subtitled.remove(&key);
        let ours = device.key();
        if state.playing.get(&ours).is_some_and(|(id, _)| *id == cast_id) {
            state.playing.remove(&ours);
        }
        drop(state);
        tracing::info!("a cast ended: {ended:?}");
    }
}

/// The subtitled playlists of the AirPlay cast with the stream key `key`.
pub(crate) async fn subtitled(casting: &Casting, key: &str, file: &str) -> Option<String> {
    let subbed = casting.state().subtitled.get(key).cloned()?;
    let stream = format!("{}/api/v1/streams/{key}/", subbed.base);
    let subtitles = format!("{}/api/v1/cast/streams/{key}/subtitles.m3u8", subbed.base);
    match file {
        "subtitles.m3u8" => {
            Some(subtitled::subtitles(&format!("{stream}{}", playback::SUBTITLES_FILE), subbed.duration_ms))
        }
        "subtitled.m3u8" => {
            let StreamAnswer::Hls { body, .. } = casting.inner.playback.stream(key, &subbed.entry).await.ok()? else {
                return None;
            };
            let playlist = subtitled::read_playlist(body).await?;
            let rendition = subtitled::Rendition { named: &subbed.named, uri: &subtitles, default: true };
            Some(subtitled::playlist(&playlist, &stream, &subbed.entry, &[rendition]))
        }
        _ => None,
    }
}
