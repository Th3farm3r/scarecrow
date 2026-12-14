//! What the node knows about other nodes: the addresses it can dial, the
//! peers it has banned, and for each connected peer its handshake, its
//! offences and its proof-of-work budget.

use std::collections::BTreeMap;

use borsh::{BorshDeserialize, BorshSerialize};
use libp2p::swarm::ConnectionId;
use libp2p::{Multiaddr, PeerId};

use crate::protocol::Handshake;

/// How long a peer that sent a failed proof of work stays banned.
pub const BAN_SECONDS: u64 = 24 * 60 * 60;

/// How many proof-of-work checks a peer may cost the node in a minute for
/// shares and blocks the node did not ask for: five times the normal rate of
/// six shares a minute.
pub const POW_BUDGET_PER_MINUTE: u32 = 30;

/// How many offences, other than a failed proof of work, end a connection.
pub const MAX_OFFENCES: u32 = 5;

/// How many addresses the peer list holds at most.
pub const MAX_KNOWN_ADDRESSES: usize = 1000;

/// How many failed dials in a row drop an address that is not a seed.
pub const MAX_DIAL_FAILURES: u32 = 10;

/// What the node stores about an address in its peer list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AddressRecord {
    /// When the node last connected to it, by the node's clock, or 0 if it
    /// never has.
    pub last_connected: u64,
    /// Failed dials since the last success.
    pub failures: u32,
}

/// How many housekeeping ticks to wait before dialing an address again,
/// for each failure in a row, up to 20.
pub const RETRY_TICKS_PER_FAILURE: u64 = 10;

/// The addresses the node can dial.
#[derive(Clone, Debug, Default)]
pub struct AddressBook {
    addresses: BTreeMap<String, AddressRecord>,
    /// The tick before which an address that failed is not dialed again.
    /// Not stored: a restart tries every address again.
    retry_at: BTreeMap<String, u64>,
    seeds: Vec<String>,
}

impl AddressBook {
    /// A book holding the seed addresses and the stored peer list.
    pub fn new(seeds: &[Multiaddr], stored: Vec<(String, AddressRecord)>) -> AddressBook {
        let mut book = AddressBook {
            addresses: stored.into_iter().collect(),
            retry_at: BTreeMap::new(),
            seeds: seeds.iter().map(ToString::to_string).collect(),
        };
        for seed in &book.seeds {
            book.addresses.entry(seed.clone()).or_default();
        }
        book
    }

    /// Every address with its record, in address order.
    pub fn records(&self) -> impl Iterator<Item = (&String, &AddressRecord)> {
        self.addresses.iter()
    }

    /// Adds an address learned from a peer, if the book has room.
    pub fn learn(&mut self, address: &Multiaddr) {
        if self.addresses.len() < MAX_KNOWN_ADDRESSES {
            self.addresses.entry(address.to_string()).or_default();
        }
    }

    /// Records a successful connection to an address.
    pub fn connected(&mut self, address: &Multiaddr, now: u64) {
        let text = address.to_string();
        self.retry_at.remove(&text);
        let record = self.addresses.entry(text).or_default();
        record.last_connected = now;
        record.failures = 0;
    }

    /// Records a failed dial at housekeeping tick `tick`. The wait before
    /// the next try grows with each failure, and an address that is not a
    /// seed is dropped after [`MAX_DIAL_FAILURES`].
    pub fn failed(&mut self, address: &Multiaddr, tick: u64) {
        let text = address.to_string();
        let is_seed = self.seeds.contains(&text);
        let Some(record) = self.addresses.get_mut(&text) else {
            return;
        };
        record.failures = record.failures.saturating_add(1);
        let wait = RETRY_TICKS_PER_FAILURE * u64::from(record.failures.min(20));
        self.retry_at
            .insert(text.clone(), tick.saturating_add(wait));
        if record.failures >= MAX_DIAL_FAILURES && !is_seed {
            self.addresses.remove(&text);
            self.retry_at.remove(&text);
        }
    }

    /// Addresses that may be dialed at housekeeping tick `tick`, those
    /// connected most recently first.
    pub fn dialable(&self, tick: u64) -> Vec<Multiaddr> {
        let mut ready: Vec<(&String, &AddressRecord)> = self
            .addresses
            .iter()
            .filter(|(text, _)| self.retry_at.get(*text).is_none_or(|at| *at <= tick))
            .collect();
        ready.sort_by_key(|(_, record)| std::cmp::Reverse(record.last_connected));
        ready
            .into_iter()
            .filter_map(|(text, _)| text.parse().ok())
            .collect()
    }

    /// Up to `count` addresses to share with a peer, those connected most
    /// recently first.
    pub fn to_share(&self, count: usize) -> Vec<String> {
        let mut all: Vec<(&String, &AddressRecord)> = self.addresses.iter().collect();
        all.sort_by_key(|(_, record)| std::cmp::Reverse(record.last_connected));
        all.into_iter()
            .take(count)
            .map(|(text, _)| text.clone())
            .collect()
    }
}

/// What the node stores about a banned peer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct BanRecord {
    /// When the ban ends, by the node's clock.
    pub until: u64,
}

/// The peers the node has banned, by peer ID.
///
/// A ban holds a peer ID, not an address: nodes behind one address, or on
/// one machine, are not banned together. A peer that makes a new identity
/// is a new peer.
#[derive(Clone, Debug, Default)]
pub struct Bans {
    bans: BTreeMap<PeerId, u64>,
}

impl Bans {
    /// The stored bans.
    pub fn new(stored: Vec<(PeerId, BanRecord)>) -> Bans {
        Bans {
            bans: stored
                .into_iter()
                .map(|(peer, record)| (peer, record.until))
                .collect(),
        }
    }

    /// Bans a peer for [`BAN_SECONDS`].
    pub fn ban(&mut self, peer: PeerId, now: u64) {
        self.bans.insert(peer, now.saturating_add(BAN_SECONDS));
    }

    /// Whether a peer is banned now.
    pub fn is_banned(&self, peer: &PeerId, now: u64) -> bool {
        self.bans.get(peer).is_some_and(|until| *until > now)
    }

    /// Forgets bans that have ended, and returns the peers they held.
    pub fn expire(&mut self, now: u64) -> Vec<PeerId> {
        let ended: Vec<PeerId> = self
            .bans
            .iter()
            .filter(|(_, until)| **until <= now)
            .map(|(peer, _)| *peer)
            .collect();
        for peer in &ended {
            self.bans.remove(peer);
        }
        ended
    }

    /// Every ban, for storage.
    pub fn records(&self) -> impl Iterator<Item = (&PeerId, BanRecord)> {
        self.bans
            .iter()
            .map(|(peer, until)| (peer, BanRecord { until: *until }))
    }
}

/// A peer's budget of proof-of-work checks for shares and blocks the node
/// did not ask for.
#[derive(Clone, Copy, Debug, Default)]
pub struct PowBudget {
    minute_start: u64,
    used: u32,
}

impl PowBudget {
    /// Takes one check from the budget, if the current minute has one left.
    pub fn try_take(&mut self, now: u64) -> bool {
        if now >= self.minute_start.saturating_add(60) || now < self.minute_start {
            self.minute_start = now;
            self.used = 0;
        }
        if self.used < POW_BUDGET_PER_MINUTE {
            self.used += 1;
            true
        } else {
            false
        }
    }
}

/// A connected peer.
#[derive(Clone, Debug)]
pub struct Peer {
    /// The connection the node uses. When two nodes dial each other at
    /// once, both keep the connection that the node with the smaller peer
    /// ID dialed, and close the other.
    pub connection: ConnectionId,
    /// Whether this node dialed it.
    pub outbound: bool,
    /// The address of the connection.
    pub address: Multiaddr,
    /// For a peer that dialed this node, the address it says it accepts
    /// connections on: the connection's IP address with the port from its
    /// handshake.
    pub announced: Option<Multiaddr>,
    /// Its latest handshake, once one has arrived.
    pub handshake: Option<Handshake>,
    /// Its offences on this connection.
    pub offences: u32,
    /// Its proof-of-work budget.
    pub budget: PowBudget,
    /// Requests to it that have not been answered.
    pub requests_in_flight: u32,
    /// The housekeeping tick at which it connected.
    pub connected_tick: u64,
}

impl Peer {
    /// A peer that has just connected.
    pub fn new(connection: ConnectionId, outbound: bool, address: Multiaddr) -> Peer {
        Peer {
            connection,
            outbound,
            address,
            announced: None,
            handshake: None,
            offences: 0,
            budget: PowBudget::default(),
            requests_in_flight: 0,
            connected_tick: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn address(port: u16) -> Multiaddr {
        format!("/ip4/127.0.0.1/tcp/{port}").parse().unwrap()
    }

    #[test]
    fn a_ban_lasts_24_hours() {
        let peer = PeerId::random();
        let mut bans = Bans::new(Vec::new());
        bans.ban(peer, 1_000);
        assert!(bans.is_banned(&peer, 1_000 + BAN_SECONDS - 1));
        assert!(!bans.is_banned(&peer, 1_000 + BAN_SECONDS));
        assert_eq!(bans.expire(1_000 + BAN_SECONDS), vec![peer]);
        assert_eq!(bans.records().count(), 0);
    }

    #[test]
    fn the_budget_allows_30_checks_a_minute() {
        let mut budget = PowBudget::default();
        for _ in 0..POW_BUDGET_PER_MINUTE {
            assert!(budget.try_take(100));
        }
        assert!(!budget.try_take(159));
        assert!(budget.try_take(160));
    }

    #[test]
    fn a_failed_address_waits_longer_after_each_failure() {
        let mut book = AddressBook::new(&[], Vec::new());
        book.learn(&address(1));
        book.failed(&address(1), 0);
        assert!(book.dialable(RETRY_TICKS_PER_FAILURE - 1).is_empty());
        assert_eq!(book.dialable(RETRY_TICKS_PER_FAILURE), vec![address(1)]);
        book.failed(&address(1), 100);
        assert!(
            book.dialable(100 + 2 * RETRY_TICKS_PER_FAILURE - 1)
                .is_empty()
        );
        book.connected(&address(1), 5);
        assert_eq!(book.dialable(0), vec![address(1)]);
    }

    #[test]
    fn an_address_that_keeps_failing_is_dropped_but_a_seed_is_kept() {
        let mut book = AddressBook::new(&[address(1)], Vec::new());
        book.learn(&address(2));
        for _ in 0..MAX_DIAL_FAILURES {
            book.failed(&address(1), 0);
            book.failed(&address(2), 0);
        }
        let kept: Vec<_> = book.records().map(|(text, _)| text.clone()).collect();
        assert_eq!(kept, vec![address(1).to_string()]);
    }

    #[test]
    fn the_book_holds_at_most_1000_addresses() {
        let mut book = AddressBook::new(&[], Vec::new());
        for port in 0..1_100 {
            book.learn(&address(port));
        }
        assert_eq!(book.records().count(), MAX_KNOWN_ADDRESSES);
    }

    #[test]
    fn the_most_recently_connected_addresses_are_shared_first() {
        let mut book = AddressBook::new(&[], Vec::new());
        for port in 1..=3 {
            book.learn(&address(port));
        }
        book.connected(&address(2), 50);
        book.connected(&address(3), 10);
        assert_eq!(
            book.to_share(2),
            vec![address(2).to_string(), address(3).to_string()]
        );
    }
}
