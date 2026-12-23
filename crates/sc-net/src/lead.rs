//! How long a chain of rules this node does not know has been ahead of its
//! own (DECISIONS.md, Q170).
//!
//! What tells a real change of the rules from a made-up one is time. After a
//! real one the newer chain keeps its lead while the old miners go on. A few
//! blocks made to look newer are ahead for minutes, until the network's own
//! chain passes them, unless their miner has more than half of all the work.

/// The lead, in blocks at this node's current block difficulty, that says
/// the node is outdated once it has held.
pub const WARNING_LEAD: u64 = 6;

/// How long that lead must hold without a break, in seconds.
pub const WARNING_AFTER_SECS: u64 = 30 * 60;

/// The lead at which the node's miner pauses once it has held.
pub const PAUSE_LEAD: u64 = 30;

/// How long that lead must hold without a break, in seconds.
pub const PAUSE_AFTER_SECS: u64 = 2 * 60 * 60;

/// A look this long after the last one is a break: the computer slept, and
/// nobody saw what the lead did meanwhile.
pub const UNSEEN_SECS: u64 = 5 * 60;

/// What the lead has come to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Lead {
    /// Since when it has been at least [`WARNING_LEAD`].
    warning_since: Option<u64>,
    /// Since when it has been at least [`PAUSE_LEAD`].
    pause_since: Option<u64>,
    looked_at: Option<u64>,
    outdated: bool,
    left_behind: bool,
}

impl Lead {
    /// Looks at the lead at `now`: `blocks`, rounded down. Without a peer
    /// (`connected`) the node hears nothing of its own chain either, so that
    /// time does not count.
    ///
    /// Once the node is outdated, or left behind, it stays so until the lead
    /// falls below [`WARNING_LEAD`]. Then everything starts again from zero.
    pub fn look(&mut self, now: u64, blocks: u64, connected: bool) {
        if blocks < WARNING_LEAD {
            *self = Lead::default();
            return;
        }
        let unseen = self
            .looked_at
            .is_some_and(|at| now.saturating_sub(at) > UNSEEN_SECS);
        if unseen || !connected {
            self.warning_since = None;
            self.pause_since = None;
        }
        self.looked_at = Some(now);
        if !connected {
            return;
        }
        let held = |since: &mut Option<u64>, seconds: u64| {
            now.saturating_sub(*since.get_or_insert(now)) >= seconds
        };
        self.outdated |= held(&mut self.warning_since, WARNING_AFTER_SECS);
        if blocks < PAUSE_LEAD {
            self.pause_since = None;
        } else {
            self.left_behind |= held(&mut self.pause_since, PAUSE_AFTER_SECS);
        }
    }

    /// Whether the node is outdated: it says so.
    pub fn is_outdated(&self) -> bool {
        self.outdated
    }

    /// Whether the network has left the node behind for good: its miner
    /// pauses.
    pub fn is_left_behind(&self) -> bool {
        self.left_behind
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Looks every minute from `from` to `to`, in minutes.
    fn minutes(lead: &mut Lead, from: u64, to: u64, blocks: u64) {
        for minute in from..=to {
            lead.look(minute * 60, blocks, true);
        }
    }

    #[test]
    fn six_blocks_for_thirty_minutes_warn() {
        let mut lead = Lead::default();
        minutes(&mut lead, 0, 29, 6);
        assert!(!lead.is_outdated());
        minutes(&mut lead, 30, 30, 6);
        assert!(lead.is_outdated());
        // However long, six do not pause the miner.
        minutes(&mut lead, 31, 1_000, 29);
        assert!(lead.is_outdated() && !lead.is_left_behind());
    }

    #[test]
    fn a_break_starts_the_thirty_minutes_again() {
        let mut lead = Lead::default();
        minutes(&mut lead, 0, 29, 9);
        minutes(&mut lead, 30, 30, 5);
        assert!(!lead.is_outdated());
        minutes(&mut lead, 31, 60, 9);
        assert!(!lead.is_outdated());
        minutes(&mut lead, 61, 61, 9);
        assert!(lead.is_outdated());
        // Below six it ends at once.
        minutes(&mut lead, 62, 62, 5);
        assert_eq!(lead, Lead::default());
    }

    #[test]
    fn thirty_blocks_for_two_hours_pause_the_miner_until_the_lead_is_below_six() {
        let mut lead = Lead::default();
        minutes(&mut lead, 0, 119, 30);
        assert!(lead.is_outdated() && !lead.is_left_behind());
        // 29 for a moment: the two hours start again, the warning stays.
        minutes(&mut lead, 120, 120, 29);
        minutes(&mut lead, 121, 240, 30);
        assert!(lead.is_outdated() && !lead.is_left_behind());
        minutes(&mut lead, 241, 241, 30);
        assert!(lead.is_left_behind());
        minutes(&mut lead, 242, 300, 6);
        assert!(lead.is_left_behind());
        minutes(&mut lead, 301, 301, 5);
        assert_eq!(lead, Lead::default());
    }

    #[test]
    fn time_nobody_watched_and_time_without_a_peer_do_not_count() {
        // Asleep for three hours.
        let mut lead = Lead::default();
        minutes(&mut lead, 0, 1, 40);
        minutes(&mut lead, 181, 210, 40);
        assert!(!lead.is_outdated());
        minutes(&mut lead, 211, 211, 40);
        assert!(lead.is_outdated());
        // Alone for three hours.
        let mut lead = Lead::default();
        minutes(&mut lead, 0, 1, 40);
        for minute in 2..180 {
            lead.look(minute * 60, 40, false);
        }
        assert!(!lead.is_outdated());
        minutes(&mut lead, 180, 209, 40);
        assert!(!lead.is_outdated());
        minutes(&mut lead, 210, 210, 40);
        assert!(lead.is_outdated() && !lead.is_left_behind());
        // Neither takes back what was already so.
        lead.look(211 * 60, 40, false);
        lead.look(900 * 60, 40, true);
        assert!(lead.is_outdated());
    }
}
