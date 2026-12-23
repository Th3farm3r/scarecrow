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
//! - No single peer can hold it back. A peer that claims a higher block
//!   counts only until asking it brings nothing new (Q157), and if no new
//!   block arrives for [`STUCK_AFTER_SECS`] while the node catches up, the
//!   miner begins anyway, and says so. Shares do not count: honest ones
//!   arrive every few seconds while a liar is connected.
//! - Once the network has left the node's chain behind for good, under rules
//!   the node does not know, it waits: what it mined would be lost
//!   (DECISIONS.md, Q170).
//!
//! A node started with `--mine-alone` mines without peers, for private
//! networks and tests.

/// How long without a peer before a miner that runs pauses. Short breaks in
/// the connection do not stop it.
pub const PAUSE_AFTER_SECS: u64 = 120;

/// How long a catching-up node may see no new block before the miner
/// begins anyway: a peer may claim a block it never sends.
pub const STUCK_AFTER_SECS: u64 = 600;

/// What the node says about its network, as the gate needs it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Look {
    /// Peers on this node's network.
    pub peers: usize,
    /// Whether it catches up.
    pub syncing: bool,
    /// The height of its best block, which rises as it catches up (Q157).
    pub best_block: u64,
    /// Whether the network has left it behind under rules it does not know
    /// (Q170).
    pub left_behind: bool,
}

/// Why the miner waits.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Waits {
    /// For a peer on its network.
    Peers,
    /// For the node to catch up with its peers.
    CatchingUp,
    /// For a newer release: the network has moved on to rules this version
    /// does not know.
    Outdated,
}

impl Waits {
    /// The name `get_mining_status` gives it.
    pub fn name(self) -> &'static str {
        match self {
            Waits::Peers => "peers",
            Waits::CatchingUp => "catching_up",
            Waits::Outdated => "outdated",
        }
    }

    /// What the terminal says about it.
    pub fn words(self) -> &'static str {
        match self {
            Waits::Peers => "no peer on this network",
            Waits::CatchingUp => "the node catches up with the network",
            Waits::Outdated => "this version doesn't know the network's rules any more",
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
    /// It pauses: the node is outdated.
    PausesOutdated,
}

/// Decides, look by look, whether the miner may work.
#[derive(Clone, Debug)]
pub struct Gate {
    alone: bool,
    /// Whether the miner works.
    working: bool,
    /// Since when no peer was seen, while there is none.
    no_peer_since: Option<u64>,
    /// The best block's height at the last look, and since when it is so.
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
        if look.left_behind {
            let change = if self.working {
                Change::PausesOutdated
            } else {
                Change::None
            };
            self.working = false;
            self.progress = None;
            return (Err(Waits::Outdated), change);
        }
        if self.working {
            return (Ok(()), Change::None);
        }
        if !look.syncing {
            self.working = true;
            self.progress = None;
            return (Ok(()), Change::Begins);
        }
        // Since when no new block arrived while the node catches up.
        let still = match self.progress {
            Some((height, since)) if height == look.best_block => since,
            _ => now,
        };
        self.progress = Some((look.best_block, still));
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

    /// A look with one peer, at these heights of best block and best share.
    fn look_at(syncing: bool, best_block: u64, _best_share: u64) -> Look {
        look(1, syncing, best_block)
    }

    fn look(peers: usize, syncing: bool, best_block: u64) -> Look {
        Look {
            peers,
            syncing,
            best_block,
            left_behind: false,
        }
    }

    #[test]
    fn a_node_left_behind_does_not_mine_until_its_chain_has_caught_up() {
        let outdated = Look {
            left_behind: true,
            ..look(2, false, 9)
        };
        let mut gate = Gate::new(false);
        assert_eq!(gate.look(0, look(2, false, 9)), (Ok(()), Change::Begins));
        assert_eq!(
            gate.look(10, outdated),
            (Err(Waits::Outdated), Change::PausesOutdated)
        );
        // However long it lasts.
        for now in [20, 700, 100_000] {
            assert_eq!(
                gate.look(now, outdated),
                (Err(Waits::Outdated), Change::None)
            );
        }
        assert_eq!(
            gate.look(100_010, look(2, false, 15)),
            (Ok(()), Change::Begins)
        );
        // One that starts outdated does not begin at all.
        assert_eq!(
            Gate::new(false).look(0, outdated),
            (Err(Waits::Outdated), Change::None)
        );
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

    /// The audit's case (network F7): on a live network the best share
    /// rises every few seconds from honest peers, so a stuck timer on the
    /// best share never ran out while one peer claimed a higher block. The
    /// timer now watches the best block.
    #[test]
    fn shares_that_keep_arriving_do_not_hold_it_back_for_ever() {
        let mut gate = Gate::new(false);
        let mut answer = Err(Waits::CatchingUp);
        for now in (0..=STUCK_AFTER_SECS).step_by(10) {
            // The best block stays at 40; a new share every 10 s.
            answer = gate.look(now, look_at(true, 40, 1000 + now)).0;
        }
        assert_eq!(answer, Ok(()));
    }

    #[test]
    fn alone_it_never_waits() {
        let mut gate = Gate::new(true);
        assert_eq!(gate.look(0, look(0, true, 5)), (Ok(()), Change::None));
        assert_eq!(gate.look(1000, look(0, false, 5)), (Ok(()), Change::None));
    }
}
