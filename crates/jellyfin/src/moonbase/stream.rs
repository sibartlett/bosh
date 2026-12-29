//! Each subscriber needs only one pending invalidation. A slow client
//! reads the latest settings when it catches up, never a queue of writes.

use std::convert::Infallible;
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use axum::body::Body;
use axum::extract::State;
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use futures_util::stream;
use tokio::sync::watch;
use uuid::Uuid;

use super::Session;
use crate::Jellyfin;

const HEARTBEAT: Duration = Duration::from_secs(30);
const PER_PROFILE: usize = 8;
const TOTAL: usize = 128;

#[derive(Default)]
pub(super) struct Subscriptions(Mutex<Vec<(Uuid, watch::Sender<()>)>>);

impl Subscriptions {
    fn subscribe(&self, profile: Uuid) -> Result<watch::Receiver<()>, StatusCode> {
        let mut streams = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        streams.retain(|(_, sender)| !sender.is_closed());
        if streams.len() >= TOTAL || streams.iter().filter(|(id, _)| *id == profile).count() >= PER_PROFILE {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        let (sender, receiver) = watch::channel(());
        streams.push((profile, sender));
        Ok(receiver)
    }

    pub(super) fn changed(&self, profile: Uuid) {
        for (id, sender) in self.0.lock().unwrap_or_else(PoisonError::into_inner).iter() {
            if *id == profile {
                sender.send_replace(());
            }
        }
    }
}

struct Stream {
    accounts: accounts::Accounts,
    credential: String,
    token: Uuid,
    profile: Uuid,
    updates: watch::Receiver<()>,
    ended: watch::Receiver<()>,
    stopping: watch::Receiver<bool>,
    connected: bool,
}

impl Stream {
    async fn next(&mut self) -> Option<&'static str> {
        let wait = tokio::time::sleep(HEARTBEAT);
        tokio::pin!(wait);
        loop {
            if *self.stopping.borrow() {
                return None;
            }
            let event = if !self.connected {
                self.connected = true;
                Some(":connected\n\n")
            } else {
                tokio::select! {
                    _ = self.stopping.changed() => return None,
                    _ = self.ended.changed() => None,
                    _ = self.updates.changed() => Some("data: {\"type\":\"settingsUpdated\"}\n\n"),
                    () = &mut wait => Some(":heartbeat\n\n"),
                }
            };
            // Check at delivery, including after backpressure, without
            // extending an idle sign-in. A failed check closes the stream.
            let current = self.accounts.jellyfin_token_checked(&self.credential).await.ok()??;
            if current.id != self.token || current.profile != self.profile {
                return None;
            }
            if event.is_some() {
                return event;
            }
        }
    }
}

pub(super) async fn open(State(jf): State<Jellyfin>, session: Session) -> Result<Response, StatusCode> {
    let stream = Stream {
        accounts: jf.inner.accounts.clone(),
        updates: jf.inner.moonbase.subscriptions.subscribe(session.token.profile)?,
        ended: jf.inner.accounts.sign_ins_ended(),
        stopping: jf.inner.stopping.subscribe(),
        credential: session.presented,
        token: session.token.id,
        profile: session.token.profile,
        connected: false,
    };
    let body = Body::from_stream(stream::unfold(stream, |mut stream| async move {
        let event = stream.next().await?;
        Some((Ok::<_, Infallible>(event), stream))
    }));
    Ok(([(header::CONTENT_TYPE, "text/event-stream"), (header::CACHE_CONTROL, "no-store")], body).into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn distinct_profiles_share_a_server_bound_and_closed_streams_free_slots() {
        let streams = Subscriptions::default();
        let mut active: Vec<_> = (1..=TOTAL).map(|n| streams.subscribe(Uuid::from_u128(n as u128)).unwrap()).collect();
        assert_eq!(streams.subscribe(Uuid::nil()).unwrap_err(), StatusCode::TOO_MANY_REQUESTS);
        active.pop();
        let mut receiver = streams.subscribe(Uuid::nil()).unwrap();
        streams.changed(Uuid::nil());
        streams.changed(Uuid::nil());
        assert!(receiver.has_changed().unwrap());
        receiver.borrow_and_update();
        assert!(!receiver.has_changed().unwrap());
        assert!(active.iter().all(|r| !r.has_changed().unwrap()));
    }
}
