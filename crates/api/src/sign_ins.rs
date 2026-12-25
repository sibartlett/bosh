//! What plays ends with its sign-in (accounts.md#what-ends-with-a-sign-in): one rule for
//! browsers and Jellyfin apps, for films, channels and downloads being
//! sent, however the sign-in ends. Told as sign-ins end and as something
//! starts, never asked for each chunk sent.

use std::collections::HashSet;
use std::time::Duration;

use playback::LiveChange;
use tokio::sync::broadcast;
use tokio::sync::broadcast::error::RecvError;
use uuid::Uuid;

use crate::{Api, AppState};

/// How soon sign-ins are checked again when they couldn't be: what plays
/// goes on meanwhile.
const AGAIN_AFTER: Duration = Duration::from_secs(5);

/// How often they're checked with nothing told, as the event stream checks
/// its own.
const CHECK_EVERY: Duration = crate::events::CHECK_EVERY;

impl Api {
    /// Ends what plays with each sign-in as it ends, in Bosh's own API and
    /// the Jellyfin-compatible one: films and episodes, sent as files or
    /// converted, channels, and downloads being sent. What was cast isn't a
    /// sign-in's: it has its own rule (casting.md#who-may-cast). Run beside
    /// the server.
    pub async fn end_with_sign_ins(self) {
        let state = self.state;
        let mut ended = state.accounts.sign_ins_ended();
        let mut plays = state.playback.get().map(playback::Playback::changes);
        let mut channels = state.tuning.get().map(live::tuning::Tuning::changes);
        loop {
            // Told from before they're checked, so one that ends meanwhile
            // is checked again; and what starts is held by then, so one
            // that ended as it started is found.
            let checked = end_over(&state).await;
            tokio::select! {
                told = ended.changed() => if told.is_err() { return },
                () = one_started(&mut plays) => {}
                () = one_started(&mut channels) => {}
                () = tokio::time::sleep(if checked.is_err() { AGAIN_AFTER } else { CHECK_EVERY }) => {}
            }
        }
    }
}

/// Waits until something starts, or may have while no one listened.
async fn one_started(changes: &mut Option<broadcast::Receiver<LiveChange>>) {
    while let Some(told) = changes {
        match told.recv().await {
            Ok(LiveChange::Started { .. }) | Err(RecvError::Lagged(_)) => return,
            Ok(_) => {}
            Err(RecvError::Closed) => *changes = None,
        }
    }
    std::future::pending().await
}

/// Checks the sign-ins something plays with, and ends what plays with
/// those over.
async fn end_over(state: &AppState) -> Result<(), accounts::AccountsError> {
    let (playback, tuning) = (state.playback.get(), state.tuning.get());
    let mut playing: HashSet<Uuid> = state.sent_to.sign_ins();
    playing.extend(playback.map(playback::Playback::sign_ins).unwrap_or_default());
    playing.extend(tuning.map(live::tuning::Tuning::sign_ins).unwrap_or_default());
    let over = state.accounts.sign_ins_over(&playing).await.inspect_err(|err| {
        tracing::warn!("whose sign-ins ended can't be read, so what plays goes on: {err}");
    })?;
    if over.is_empty() {
        return Ok(());
    }
    state.sent_to.end(&over);
    let plays = playback.map_or(0, |playback| playback.end_signed_out(&over));
    let channels = tuning.map_or(0, |tuning| tuning.end_signed_out(&over));
    tracing::info!("{} sign-ins ended, with {plays} plays and {channels} channels", over.len());
    Ok(())
}
