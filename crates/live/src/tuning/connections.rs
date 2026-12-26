//! Who gets a provider's connection (live.md#connections), as rules alone:
//! the tuners that hold them, who holds each, and what one more claimant
//! may do. Each provider's connections are counted on their own; a tuner
//! holds one however many watch it.
//!
//! From first to last: local recordings, local viewers, paired recordings,
//! paired viewers. Paired viewers and recordings come with pairings
//! (phase 2): the rules are here so the reserve means what it says.

/// Who holds a connection, or asks for one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Holder {
    /// A recording scheduled on this server: it comes first, and is never
    /// taken over.
    LocalRecording,
    LocalViewers,
    /// A recording a home server asked for.
    PairedRecording,
    PairedViewers,
}

impl Holder {
    fn local(self) -> bool {
        matches!(self, Self::LocalRecording | Self::LocalViewers)
    }
}

/// A connection in use, as the rules see it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InUse {
    pub holder: Holder,
    /// No one watches or records it, but for what gives way by itself to
    /// the one asking: it goes when needed.
    pub idle: bool,
}

/// What one more claimant may do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// A connection is free for it.
    Free,
    /// The idle tuner at this index lets its connection go.
    LetGo(usize),
    /// The tuner at this index is taken back from paired viewers or a
    /// paired recording, without asking.
    TakeBack(usize),
    /// A local recording takes a local viewer's connection: the viewers at
    /// this index are told.
    Record(usize),
    /// Every connection is held by those it can't take: it may only take
    /// one over where the rules allow ([`may_take_over`]).
    Full,
}

/// The connections a provider has for this server: its limit, less what
/// the reserve keeps from paired claimants.
pub fn decide(claimant: Holder, limit: u32, reserve: u32, in_use: &[InUse]) -> Decision {
    let used = u32::try_from(in_use.len()).unwrap_or(u32::MAX);
    // The reserve is kept for local use only when the provider has more
    // than it: one connection is everyone's.
    let reserve = if limit > 1 { reserve.min(limit) } else { 0 };
    let room = if claimant.local() { limit } else { limit.saturating_sub(reserve) };
    let paired_used = u32::try_from(in_use.iter().filter(|c| !c.holder.local()).count()).unwrap_or(u32::MAX);
    if used < limit && (claimant.local() || paired_used < room) {
        return Decision::Free;
    }
    // An idle tuner gives its connection up first: the one asking costs no
    // one else anything.
    if let Some(idle) = in_use.iter().position(|c| c.idle) {
        // A paired claimant only within what's left it.
        if claimant.local() || paired_used < room || !in_use[idle].holder.local() {
            return Decision::LetGo(idle);
        }
    }
    if claimant.local() {
        // Paired viewers use only what local ones leave.
        let paired = |holder: Holder| in_use.iter().position(|c| c.holder == holder);
        if let Some(at) = paired(Holder::PairedViewers).or_else(|| paired(Holder::PairedRecording)) {
            return Decision::TakeBack(at);
        }
        if claimant == Holder::LocalRecording
            && let Some(at) = in_use.iter().position(|c| c.holder == Holder::LocalViewers)
        {
            return Decision::Record(at);
        }
    }
    Decision::Full
}

/// A viewer watching a connection, as taking it over looks at them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Watcher {
    pub account: uuid::Uuid,
    pub admin: bool,
}

/// Whether someone may take over a connection held by local viewers
/// (live.md#taking-over-among-local-viewers): one only they watch (on
/// another device, say), or as an administrator one no other
/// administrator watches. A recording is never taken over; nor is a
/// connection no one watches, which needs no taking.
pub fn may_take_over(account: uuid::Uuid, admin: bool, recording: bool, watchers: &[Watcher]) -> bool {
    !recording && watchers.iter().all(|w| w.account == account || (admin && !w.admin))
}

#[cfg(test)]
mod tests {
    use uuid::Uuid;

    use super::*;

    fn held(holder: Holder) -> InUse {
        InUse { holder, idle: false }
    }

    #[test]
    fn a_connection_free_is_taken() {
        assert_eq!(decide(Holder::LocalViewers, 2, 1, &[held(Holder::LocalViewers)]), Decision::Free);
        assert_eq!(decide(Holder::LocalViewers, 1, 0, &[held(Holder::LocalViewers)]), Decision::Full);
    }

    #[test]
    fn an_idle_tuner_lets_its_connection_go() {
        let idle = InUse { holder: Holder::LocalViewers, idle: true };
        assert_eq!(decide(Holder::LocalViewers, 1, 0, &[idle]), Decision::LetGo(0));
    }

    #[test]
    fn the_reserve_is_kept_from_paired_viewers_even_free() {
        // Three connections, one kept: paired viewers have two.
        let two_paired = [held(Holder::PairedViewers), held(Holder::PairedViewers)];
        assert_eq!(decide(Holder::PairedViewers, 3, 1, &[held(Holder::PairedViewers)]), Decision::Free);
        assert_eq!(decide(Holder::PairedViewers, 3, 1, &two_paired), Decision::Full, "the third is kept");
        // Local viewers take the kept one, and every other.
        assert_eq!(decide(Holder::LocalViewers, 3, 1, &two_paired), Decision::Free);
        // A provider with one connection keeps none.
        assert_eq!(decide(Holder::PairedViewers, 1, 1, &[]), Decision::Free);
    }

    #[test]
    fn local_viewers_take_back_what_paired_ones_hold() {
        let full = [held(Holder::LocalViewers), held(Holder::PairedRecording), held(Holder::PairedViewers)];
        assert_eq!(decide(Holder::LocalViewers, 3, 0, &full), Decision::TakeBack(2), "paired viewers first");
        assert_eq!(decide(Holder::PairedViewers, 3, 0, &full), Decision::Full, "never between pairings");
    }

    #[test]
    fn a_local_recording_comes_before_local_viewers() {
        let full = [held(Holder::LocalRecording), held(Holder::LocalViewers)];
        assert_eq!(decide(Holder::LocalRecording, 2, 0, &full), Decision::Record(1));
        assert_eq!(decide(Holder::LocalViewers, 2, 0, &full), Decision::Full);
        assert_eq!(decide(Holder::LocalRecording, 1, 0, &[held(Holder::LocalRecording)]), Decision::Full);
    }

    #[test]
    fn who_may_take_over() {
        let (me, them) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let member = Watcher { account: them, admin: false };
        let admin = Watcher { account: them, admin: true };
        let mine = Watcher { account: me, admin: false };
        assert!(may_take_over(me, false, false, &[mine]), "only they watch it");
        assert!(!may_take_over(me, false, false, &[mine, member]), "someone else watches too");
        assert!(may_take_over(me, true, false, &[member, mine]), "an administrator, from members");
        assert!(!may_take_over(me, true, false, &[admin]), "never from another administrator");
        assert!(!may_take_over(me, true, true, &[]), "never a recording");
    }
}
