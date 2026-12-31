//! Enter and leave timed playback without replacing the loaded item.
use super::*;
use crate::synchronized::{Event as GroupEvent, Probe};

impl<S: AsyncRead + AsyncWrite + Unpin + Send + 'static> Transport<S> {
    pub(in crate::airplay::player) fn running(
        session: Session<S>,
        playing: &Playing,
        url: &str,
        requests: Requests,
    ) -> Self {
        let mut tv = Self::at(session, url.to_owned(), playing.position_ms);
        tv.item.clone_from(&playing.item);
        tv.duration = Some(playing.duration_ms);
        tv.requests = requests;
        tv.rate = 1000;
        tv.changed = tv.now();
        tv.last_good = tv.changed;
        tv.release.sent = -1;
        tv.revision = Some(1);
        tv
    }

    pub(in crate::airplay::player) fn return_to(self, playing: &mut Playing) -> (Session<S>, Requests) {
        playing.item = self.item;
        playing.position_ms = self.position;
        playing.state = Some(if self.rate == 0 { State::Paused } else { State::Playing });
        (self.session, self.requests)
    }

    pub(crate) async fn settle(&mut self, plan: &SyncPlan) -> io::Result<()> {
        let rate = if plan.mode == SyncMode::Pause { 0 } else { 1000 };
        if self.rate == 0 || rate == 0 || self.revision != Some(plan.revision.saturating_sub(1)) {
            let position =
                plan.position_ms.saturating_add(if rate == 0 { 0 } else { (self.now() - plan.at_ms).max(0) });
            if self.position.abs_diff(position) > 250 {
                self.seek(position, Start::Seek).await?;
            }
        }
        if self.rate != rate {
            self.speed(rate).await?;
        }
        Ok(())
    }

    pub(crate) fn ordinary(self) -> (super::super::Player, mpsc::Receiver<Event>) {
        let (commands, received) = mpsc::channel(8);
        let (events, ours) = mpsc::channel(32);
        let playing = Playing {
            item: self.item,
            position_ms: self.position,
            duration_ms: self.duration.unwrap_or(0),
            state: None,
        };
        tokio::spawn(self.session.drive(playing, self.url, received, events, None, self.requests));
        (super::super::Player { commands }, ours)
    }

    pub(in crate::airplay::player) async fn follow(
        &mut self,
        mut probe: Probe,
        commands: &mut mpsc::Receiver<Command>,
        pending: &mut Option<Command>,
    ) -> io::Result<bool> {
        // A probe never sends a rate, seek or load. A queued local command
        // invalidates it, as does a gap in the two measured intervals.
        let plan = SyncPlan {
            live: None,
            attached: Some(probe.media),
            release: false,
            session: uuid::Uuid::nil(),
            ticket: None,
            work: None,
            mode: SyncMode::Play,
            revision: 1,
            position_ms: self.position,
            at_ms: self.changed,
            rate_per_mille: 1000,
            status: targets::SyncStatus::Waiting,
        };
        // The probe already asks for status. Preserve any other command
        // for the ordinary loop and give it precedence over attachment.
        let mut interrupted = || {
            while let Ok(cmd) = commands.try_recv() {
                if !matches!(cmd, Command::Status) {
                    *pending = Some(cmd);
                    return true;
                }
            }
            commands.is_closed()
        };
        for i in 0..3 {
            if i > 0 {
                tokio::time::sleep(POLL).await;
            }
            if interrupted() || probe.plans.has_changed().is_err() {
                return Ok(true);
            }
            let sample = self.poll(&plan).await?;
            if i == 2 {
                let Some(sample) = sample.filter(|s| s.state == SyncState::Playing && s.rate == 1000) else {
                    return Ok(true);
                };
                if interrupted() || probe.answer.take().is_none_or(|a| a.send(sample).is_err()) {
                    return Ok(true);
                }
            }
        }
        if probe.plans.changed().await.is_err() {
            return Ok(true);
        }
        self.use_timing(probe.timing.clone(), false);
        let mut normal_only = false;
        loop {
            let Some(mut plan) = probe.plans.borrow_and_update().clone() else { return Ok(true) };
            if plan.release {
                probe.settling(plan.position_ms);
                self.settle(&plan).await?;
                probe.release();
                return Ok(true);
            }
            let Some(ticket) = plan.ticket.filter(|_| plan.attached == Some(probe.media)) else {
                self.close().await;
                return Ok(false);
            };
            if normal_only {
                plan.rate_per_mille = 1000;
            }
            if let Err(error) = self.apply(&plan).await {
                if plan.rate_per_mille == 1000 {
                    return Err(error);
                }
                self.speed(1000).await?;
                normal_only = true;
                probe.rate_refused();
            }
            tokio::select! {
                change=probe.plans.changed()=> {
                    if change.is_err() {self.close().await;return Ok(false);}
                    continue;
                }
                cmd=commands.recv()=>match cmd {
                    Some(Command::Stop(done))=>{self.close().await;let _=done.send(());return Ok(false);}
                    None=>return Ok(false),
                    _=>continue,
                },
                _=tokio::time::sleep(self.wait(&plan))=>{}
            }
            let sample = match tokio::time::timeout(Duration::from_secs(2), self.poll(&plan)).await {
                Ok(Ok(sample)) => sample,
                Ok(Err(_)) if self.mismatch.is_some() && !matches!(self.rate, 0 | 1000) => {
                    self.speed(1000).await?;
                    normal_only = true;
                    probe.rate_refused();
                    continue;
                }
                Ok(Err(error)) => return Err(error),
                Err(_) => return Err(invalid("AirPlay timing timed out")),
            };
            let Some(s) = sample else { continue };
            if probe.plans.has_changed().unwrap_or(true) {
                continue;
            }
            probe.status(s);
            let reading = s.reading(&plan, ticket, probe.media);
            if probe.events.send(GroupEvent::Reading(reading)).await.is_err() {
                return Ok(false);
            }
        }
    }
}
