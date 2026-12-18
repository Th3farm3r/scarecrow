//! Whether the miner may work: only with the network.
//!
//! A node without a peer on its own network mines a chain of its own, and
//! everything on it is lost when it meets the real one. So the miner
//! [`Gate`] holds it back:
//!
//! - It begins once the node has a peer on its network and has caught up
//!   once.
//! - With no such peer for [`PAUSE_AFTER_SECS`], it pauses, and goes on by
//!   itself once a peer is back and the node has caught up again.
//! - No single peer can hold it back: a node counts as catching up as soon
//!   as any peer claims a higher block. If nothing new arrives for
//!   [`STUCK_AFTER_SECS`], the miner begins anyway, and says so.
//!
//! A node started with `--mine-alone` mines without peers, for private
//! networks and tests.

/// How long without a peer before a miner that runs pauses. Short breaks in
/// the connection do not stop it.
pub const PAUSE_AFTER_SECS: u64 = 120;

/// How long a catching-up node may see nothing new before the miner begins
/// anyway: a peer may claim a block it never sends.
pub const STUCK_AFTER_SECS: u64 = 600;

/// What the node says about its network, as the gate needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// Peers on this node's network.
    pub peers: usize,
    /// Whether it catches up.
    pub syncing: bool,
    /// The height of its best share, which rises with anything new.
    pub best_share: u64,
}

/// Why the miner waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    /// For a peer on its network.
    Peers,
    /// For the node to catch up with its peers.
    CatchingUp,
}

impl Waits {
    /// The name `get_mining_status` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Waits::Peers => "peers",
            Waits::CatchingUp => "catching_up",
        }
    }

    /// What the terminal says about it.
    pub fn words(self) -> &'static str {
        match self {
            Waits::Peers => "no peer on this network",
            Waits::CatchingUp => "the node catches up with the network",
        }
    }
}

/// What changed at a look, for the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Change {
    /// Nothing worth a line.
    None,
    /// The miner begins, or goes on after a pause.
    Begins,
    /// It begins although a peer still claims a higher block.
    BeginsStuck,
    /// It pauses: no peer for [`PAUSE_AFTER_SECS`].
    Pauses,
}

/// Decides, look by look, whether the miner may work.
#[derive(Clone, Debug)]
pub struct Gate {
    alone: bool,
    /// Whether the miner works.
    working: bool,
    /// Since when no peer was seen, while there is none.
    no_peer_since: Option<u64>,
    /// The best share's height at the last look, and since when it is so.
    progress: Option<(u64, u64)>,
}

impl Gate {
    /// A gate for a miner that is switched on now. With `alone`, it never
    /// holds the miner back.
    pub fn new(alone: bool) -> Gate {
        Gate {
            alone,
            working: alone,
            no_peer_since: None,
            progress: None,
        }
    }

    /// Whether the miner may work at `now`, a Unix time, and what changed.
    pub fn look(&mut self, now: u64, look: Look) -> (Result<(), Waits>, Change) {
        if self.alone {
            return (Ok(()), Change::None);
        }
        if look.peers == 0 {
            let since = *self.no_peer_since.get_or_insert(now);
            if self.working && now.saturating_sub(since) < PAUSE_AFTER_SECS {
                return (Ok(()), Change::None);
            }
            let change = if self.working {
                Change::Pauses
            } else {
                Change::None
            };
            self.working = false;
            self.progress = None;
            return (Err(Waits::Peers), change);
        }
        self.no_peer_since = None;
        if self.working {
            return (Ok(()), Change::None);
        }
        if !look.syncing {
            self.working = true;
            self.progress = None;
            return (Ok(()), Change::Begins);
        }
        // Since when nothing new arrived while the node catches up.
        let still = match self.progress {
            Some((height, since)) if height == look.best_share => since,
            _ => now,
        };
        self.progress = Some((look.best_share, still));
        if now.saturating_sub(still) >= STUCK_AFTER_SECS {
            self.working = true;
            self.progress = None;
            return (Ok(()), Change::BeginsStuck);
        }
        (Err(Waits::CatchingUp), Change::None)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn look(peers: usize, syncing: bool, best_share: u64) -> Look {
        Look {
            peers,
            syncing,
            best_share,
        }
    }

    #[test]
    fn without_a_peer_it_waits() {
        let mut gate = Gate::new(false);
        for now in [0, 60, 600, 6000] {
            assert_eq!(gate.look(now, look(0, false, 5)).0, Err(Waits::Peers));
        }
    }

    #[test]
    fn it_begins_with_a_peer_once_it_has_caught_up() {
        let mut gate = Gate::new(false);
        assert_eq!(gate.look(0, look(1, true, 5)).0, Err(Waits::CatchingUp));
        assert_eq!(gate.look(10, look(1, true, 9)).0, Err(Waits::CatchingUp));
        assert_eq!(gate.look(20, look(1, false, 12)), (Ok(()), Change::Begins));
        // Catching up again later does not stop it.
        assert_eq!(gate.look(30, look(1, true, 12)), (Ok(()), Change::None));
    }

    #[test]
    fn a_short_break_in_the_connection_does_not_stop_it() {
        let mut gate = Gate::new(false);
        assert_eq!(gate.look(0, look(1, false, 5)).0, Ok(()));
        assert_eq!(gate.look(10, look(0, false, 5)).0, Ok(()));
        assert_eq!(
            gate.look(10 + PAUSE_AFTER_SECS - 1, look(0, false, 6)).0,
            Ok(())
        );
        assert_eq!(gate.look(200, look(2, false, 7)).0, Ok(()));
        // The break is counted afresh.
        assert_eq!(gate.look(210, look(0, false, 7)).0, Ok(()));
        assert_eq!(gate.look(300, look(0, false, 7)).0, Ok(()));
    }

    #[test]
    fn with_no_peer_for_two_minutes_it_pauses_and_goes_on_by_itself() {
        let mut gate = Gate::new(false);
        assert_eq!(gate.look(0, look(1, false, 5)).0, Ok(()));
        assert_eq!(gate.look(10, look(0, false, 5)).0, Ok(()));
        assert_eq!(
            gate.look(10 + PAUSE_AFTER_SECS, look(0, false, 5)),
            (Err(Waits::Peers), Change::Pauses)
        );
        assert_eq!(
            gate.look(1000, look(0, false, 5)),
            (Err(Waits::Peers), Change::None)
        );
        // A peer is back: it catches up first, then goes on.
        assert_eq!(gate.look(1010, look(1, true, 5)).0, Err(Waits::CatchingUp));
        assert_eq!(gate.look(1020, look(1, false, 8)), (Ok(()), Change::Begins));
    }

    #[test]
    fn no_single_peer_can_hold_it_back() {
        let mut gate = Gate::new(false);
        // A peer claims a higher block, and sends nothing.
        assert_eq!(gate.look(0, look(1, true, 5)).0, Err(Waits::CatchingUp));
        assert_eq!(
            gate.look(STUCK_AFTER_SECS - 1, look(1, true, 5)).0,
            Err(Waits::CatchingUp)
        );
        assert_eq!(
            gate.look(STUCK_AFTER_SECS, look(1, true, 5)),
            (Ok(()), Change::BeginsStuck)
        );
    }

    #[test]
    fn while_something_new_arrives_it_waits_for_the_catching_up() {
        let mut gate = Gate::new(false);
        for (step, now) in (0..20).map(|step| (step, step * 100)) {
            assert_eq!(
                gate.look(now, look(1, true, step)).0,
                Err(Waits::CatchingUp),
                "at {now}"
            );
        }
    }

    #[test]
    fn alone_it_never_waits() {
        let mut gate = Gate::new(true);
        assert_eq!(gate.look(0, look(0, true, 5)), (Ok(()), Change::None));
        assert_eq!(gate.look(1000, look(0, false, 5)), (Ok(()), Change::None));
    }
}
