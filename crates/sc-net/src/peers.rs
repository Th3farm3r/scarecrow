//! What the node knows about other nodes: the addresses it can dial, the
//! peers it has banned, and for each connected peer its handshake, its
//! offences and its proof-of-work budget.

use std::collections::BTreeMap;
use std::collections::hash_map::RandomState;
use std::hash::BuildHasher;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use borsh::{BorshDeserialize, BorshSerialize};
use libp2p::swarm::ConnectionId;
use libp2p::{Multiaddr, PeerId};

use crate::protocol::Handshake;
use crate::traffic::Counters;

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

/// How many addresses of one IP the peer list holds (DECISIONS.md, Q155).
pub const MAX_ADDRESSES_PER_IP: usize = 2;

/// How many addresses of one group, see [`book_group`], the peer list holds
/// (Q155).
pub const MAX_ADDRESSES_PER_GROUP: usize = 32;

/// How many addresses learned from peers of one group the peer list holds
/// (Q155).
pub const MAX_ADDRESSES_PER_SOURCE: usize = 64;

/// What an IP address is to the peer list (Q155).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    /// No node can be dialed on it: unspecified, "this network",
    /// multicast or broadcast.
    Never,
    /// This machine.
    Loopback,
    /// A local network: private, link-local, shared (100.64/10), or an IPv6
    /// unique local or link-local address.
    Local,
    /// Anything else.
    Public,
}

/// What `ip` is to the peer list. An IPv4 address written as IPv6 counts as
/// IPv4.
pub fn reach_of(ip: IpAddr) -> Reach {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, _, _] = ip.octets();
            if a == 0 || ip.is_multicast() || ip.is_broadcast() {
                Reach::Never
            } else if ip.is_loopback() {
                Reach::Loopback
            } else if ip.is_private() || ip.is_link_local() || (a == 100 && b & 0xc0 == 64) {
                Reach::Local
            } else {
                Reach::Public
            }
        }
        IpAddr::V6(ip) => {
            let first = ip.segments()[0];
            if ip.is_unspecified() || ip.is_multicast() {
                Reach::Never
            } else if ip.is_loopback() {
                Reach::Loopback
            } else if first & 0xfe00 == 0xfc00 || first & 0xffc0 == 0xfe80 {
                Reach::Local
            } else {
                Reach::Public
            }
        }
    }
}

/// The group of an IP address in the peer list: its /16 for a public IPv4
/// address, its /32 for a public IPv6 address, and the address itself on a
/// local network or this machine, where each machine stands alone (Q155).
pub fn book_group(ip: IpAddr) -> Vec<u8> {
    let ip = ip.to_canonical();
    match (reach_of(ip), ip) {
        (Reach::Public, IpAddr::V4(ip)) => vec![4, ip.octets()[0], ip.octets()[1]],
        (Reach::Public, IpAddr::V6(ip)) => [&[6][..], &ip.octets()[..4]].concat(),
        (_, IpAddr::V4(ip)) => [&[0, 4][..], &ip.octets()[..]].concat(),
        (_, IpAddr::V6(ip)) => [&[0, 6][..], &ip.octets()[..]].concat(),
    }
}

/// What the node stores about an address in its peer list.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct AddressRecord {
    /// When the node last connected to it, by the node's clock, or 0 if it
    /// never has.
    pub last_connected: u64,
    /// Failed dials since the last success.
    pub failures: u32,
    /// Whether it is the anchor: see [`AddressBook::set_anchor`]. Addresses
    /// stored before this was kept have only the first two fields: see
    /// [`AddressRecord::decode`].
    pub anchor: bool,
}

impl AddressRecord {
    /// A stored address, in either form.
    pub fn decode(bytes: &[u8]) -> Option<AddressRecord> {
        sc_primitives::decode::<AddressRecord>(bytes)
            .ok()
            .or_else(|| {
                sc_primitives::decode::<(u64, u32)>(bytes)
                    .ok()
                    .map(|(last_connected, failures)| AddressRecord {
                        last_connected,
                        failures,
                        anchor: false,
                    })
            })
    }
}

/// How long an outbound peer has been connected before it can become the
/// anchor, in seconds (Q175).
pub const ANCHOR_AFTER: u64 = 60 * 60;

/// How many housekeeping ticks to wait before dialing an address again,
/// for each failure in a row, up to 20.
pub const RETRY_TICKS_PER_FAILURE: u64 = 10;

/// The addresses the node can dial (Q155):
/// - only addresses some node could dial: public ones, and loopback or local
///   ones only for a node that listens on such an address or has a seed on
///   one;
/// - at most [`MAX_ADDRESSES_PER_IP`] of one IP and
///   [`MAX_ADDRESSES_PER_GROUP`] of one group, and at most
///   [`MAX_ADDRESSES_PER_SOURCE`] learned from peers of one group;
/// - when full, a new address takes the place of one chosen by a key of this
///   node's own, which no one else can foresee, from those never connected
///   to if there are any. Seeds are never dropped.
#[derive(Clone, Debug, Default)]
pub struct AddressBook {
    addresses: BTreeMap<String, AddressRecord>,
    /// The tick before which an address that failed is not dialed again.
    /// Not stored: a restart tries every address again.
    retry_at: BTreeMap<String, u64>,
    seeds: Vec<String>,
    /// Each address's IP and group.
    groups: BTreeMap<String, (IpAddr, Vec<u8>)>,
    /// The group of the peer each address was learned from. Not stored.
    sources: BTreeMap<String, Vec<u8>>,
    /// Whether loopback and local addresses are learned.
    takes_loopback: bool,
    takes_local: bool,
    /// The key of the choice of which address leaves a full book.
    key: RandomState,
}

impl AddressBook {
    /// A book holding the seed addresses and the stored peer list, for a
    /// node that listens on `listen`. The stored addresses pass the same
    /// checks as learned ones.
    pub fn new(
        seeds: &[Multiaddr],
        listen: &[Multiaddr],
        stored: Vec<(String, AddressRecord)>,
    ) -> AddressBook {
        let reaches: Vec<Reach> = seeds
            .iter()
            .chain(listen)
            .filter_map(ip_of)
            .map(reach_of)
            .collect();
        let mut book = AddressBook {
            seeds: seeds.iter().map(ToString::to_string).collect(),
            takes_loopback: reaches.contains(&Reach::Loopback),
            takes_local: reaches.contains(&Reach::Local),
            ..AddressBook::default()
        };
        for seed in seeds {
            book.insert(seed, AddressRecord::default(), None);
        }
        for (text, record) in stored {
            if let Ok(address) = text.parse::<Multiaddr>()
                && book.may_learn(&address, None)
            {
                let anchor = record.anchor && book.may_be_anchor(&address);
                book.insert(&address, AddressRecord { anchor, ..record }, None);
            }
        }
        book
    }

    /// Whether `address` may join the book, learned from a peer at
    /// `source`, if there is room.
    fn may_learn(&self, address: &Multiaddr, source: Option<&Vec<u8>>) -> bool {
        let Some(ip) = ip_of(address).map(|ip| ip.to_canonical()) else {
            return false;
        };
        let fits = match reach_of(ip) {
            Reach::Never => false,
            Reach::Loopback => self.takes_loopback,
            Reach::Local => self.takes_local,
            Reach::Public => true,
        };
        let group = book_group(ip);
        fits && self
            .groups
            .values()
            .filter(|(other, _)| *other == ip)
            .count()
            < MAX_ADDRESSES_PER_IP
            && self
                .groups
                .values()
                .filter(|(_, other)| *other == group)
                .count()
                < MAX_ADDRESSES_PER_GROUP
            && source.is_none_or(|source| {
                self.sources
                    .values()
                    .filter(|other| *other == source)
                    .count()
                    < MAX_ADDRESSES_PER_SOURCE
            })
    }

    fn insert(&mut self, address: &Multiaddr, record: AddressRecord, source: Option<Vec<u8>>) {
        let text = address.to_string();
        if let Some(ip) = ip_of(address).map(|ip| ip.to_canonical()) {
            self.groups.insert(text.clone(), (ip, book_group(ip)));
        }
        if let Some(source) = source {
            self.sources.insert(text.clone(), source);
        }
        self.addresses.insert(text, record);
    }

    fn remove(&mut self, text: &str) {
        self.addresses.remove(text);
        self.retry_at.remove(text);
        self.groups.remove(text);
        self.sources.remove(text);
    }

    /// Makes room for one address: drops one that is not a seed, chosen
    /// by this node's key, from those never connected to if there are any.
    fn make_room(&mut self) {
        let choice = |never: bool| {
            self.addresses
                .iter()
                .filter(|(text, record)| {
                    !self.seeds.contains(text)
                        && !record.anchor
                        && (!never || record.last_connected == 0)
                })
                .min_by_key(|(text, _)| self.key.hash_one(text))
                .map(|(text, _)| text.clone())
        };
        if let Some(text) = choice(true).or_else(|| choice(false)) {
            self.remove(&text);
        }
    }

    /// The anchor, if there is one: the address of an earlier peer that this
    /// node goes back to after a restart, and keeps an outbound slot for
    /// while it is away (Q175).
    pub fn anchor(&self) -> Option<(Multiaddr, AddressRecord)> {
        self.addresses
            .iter()
            .find(|(_, record)| record.anchor)
            .and_then(|(text, record)| Some((text.parse().ok()?, *record)))
    }

    /// Whether an address could be the anchor: not one on the machine of a
    /// seed, whose slots are for newcomers.
    pub fn may_be_anchor(&self, address: &Multiaddr) -> bool {
        let seeds = self
            .seeds
            .iter()
            .filter_map(|seed| ip_of(&seed.parse().ok()?));
        ip_of(address).is_some_and(|ip| {
            seeds
                .into_iter()
                .all(|seed| seed.to_canonical() != ip.to_canonical())
        })
    }

    /// Makes an address of the book the only anchor, or with `None` has none.
    pub fn set_anchor(&mut self, address: Option<&Multiaddr>) {
        let anchor = address.map(ToString::to_string);
        for (text, record) in &mut self.addresses {
            record.anchor = Some(text) == anchor.as_ref();
        }
    }

    /// Whether an address may be dialed at housekeeping tick `tick`: it did
    /// not fail too short a time ago.
    pub fn may_dial(&self, address: &Multiaddr, tick: u64) -> bool {
        self.retry_at
            .get(&address.to_string())
            .is_none_or(|at| *at <= tick)
    }

    /// Every address with its record, in address order.
    pub fn records(&self) -> impl Iterator<Item = (&String, &AddressRecord)> {
        self.addresses.iter()
    }

    /// Adds an address learned from a peer at `source`, or given by hand
    /// if `None`, if it may join the book (see [`AddressBook`]). Returns
    /// whether the book holds it.
    pub fn learn(&mut self, address: &Multiaddr, source: Option<IpAddr>) -> bool {
        if self.addresses.contains_key(&address.to_string()) {
            return true;
        }
        let source = source.map(book_group);
        if !self.may_learn(address, source.as_ref()) {
            return false;
        }
        if self.addresses.len() >= MAX_KNOWN_ADDRESSES {
            self.make_room();
        }
        self.insert(address, AddressRecord::default(), source);
        true
    }

    /// Records a successful connection to an address.
    pub fn connected(&mut self, address: &Multiaddr, now: u64) {
        let text = address.to_string();
        self.retry_at.remove(&text);
        if !self.addresses.contains_key(&text) {
            if self.addresses.len() >= MAX_KNOWN_ADDRESSES {
                self.make_room();
            }
            self.insert(address, AddressRecord::default(), None);
        }
        if let Some(record) = self.addresses.get_mut(&text) {
            record.last_connected = now;
            record.failures = 0;
        }
    }

    /// Records a failed dial at housekeeping tick `tick`. The wait before
    /// the next try grows with each failure, and an address that is not a
    /// seed or the anchor is dropped after [`MAX_DIAL_FAILURES`].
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
        if record.failures >= MAX_DIAL_FAILURES && !is_seed && !record.anchor {
            self.remove(&text);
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

/// What the node stores about a ban.
#[derive(Clone, Copy, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
pub struct BanRecord {
    /// When the ban ends, by the node's clock.
    pub until: u64,
    /// Whether the person running the node banned it, and not the node.
    /// Bans stored before this was kept have only `until`: see
    /// [`BanRecord::decode`].
    pub by_hand: bool,
}

impl BanRecord {
    /// A stored ban, in either form.
    pub fn decode(bytes: &[u8]) -> Option<BanRecord> {
        sc_primitives::decode::<BanRecord>(bytes).ok().or_else(|| {
            sc_primitives::decode::<u64>(bytes)
                .ok()
                .map(|until| BanRecord {
                    until,
                    by_hand: false,
                })
        })
    }
}

/// What a ban covers: a peer ID, or the address it came from.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, BorshSerialize, BorshDeserialize)]
pub enum BanTarget {
    /// A peer ID, as its bytes.
    Peer(Vec<u8>),
    /// An IPv4 address.
    Ipv4([u8; 4]),
    /// The first 64 bits of an IPv6 address: one network, as an ISP
    /// usually gives a customer at least that much.
    Ipv6Prefix([u8; 8]),
}

impl BanTarget {
    /// The target for a peer ID.
    pub fn peer(peer: &PeerId) -> BanTarget {
        BanTarget::Peer(peer.to_bytes())
    }

    /// The target for an IP address, or `None` for a loopback address,
    /// which is never banned: every node on one machine shares it. An
    /// IPv4 address written as IPv6 counts as IPv4.
    pub fn address(ip: IpAddr) -> Option<BanTarget> {
        let ip = ip.to_canonical();
        if ip.is_loopback() {
            return None;
        }
        Some(match ip {
            IpAddr::V4(ip) => BanTarget::Ipv4(ip.octets()),
            IpAddr::V6(ip) => {
                let mut prefix = [0u8; 8];
                prefix.copy_from_slice(&ip.octets()[..8]);
                BanTarget::Ipv6Prefix(prefix)
            }
        })
    }
}

/// The node's bans, by peer ID and by address.
///
/// A node takes a new peer ID at every start, so a ban on the peer ID alone
/// would end at a restart. A ban therefore also covers the address the peer
/// came from: its IPv4 address, or its IPv6 /64 prefix. Loopback addresses
/// are never banned by address.
#[derive(Clone, Debug, Default)]
pub struct Bans {
    bans: BTreeMap<BanTarget, BanRecord>,
}

impl Bans {
    /// The stored bans.
    pub fn new(stored: Vec<(BanTarget, BanRecord)>) -> Bans {
        Bans {
            bans: stored.into_iter().collect(),
        }
    }

    /// Bans a peer, and the address it came from, for [`BAN_SECONDS`].
    pub fn ban(&mut self, peer: &PeerId, address: Option<IpAddr>, now: u64) {
        self.ban_for(peer, address, now, false);
    }

    /// Bans a peer and its address for [`BAN_SECONDS`], as [`Bans::ban`]
    /// does, and notes who decided it.
    pub fn ban_for(&mut self, peer: &PeerId, address: Option<IpAddr>, now: u64, by_hand: bool) {
        let record = BanRecord {
            until: now.saturating_add(BAN_SECONDS),
            by_hand,
        };
        self.bans.insert(BanTarget::peer(peer), record);
        if let Some(target) = address.and_then(BanTarget::address) {
            self.bans.insert(target, record);
        }
    }

    /// Lifts a ban, and returns the peer ID it held, if it held one.
    pub fn lift(&mut self, target: &BanTarget) -> Option<PeerId> {
        self.bans.remove(target)?;
        match target {
            BanTarget::Peer(bytes) => PeerId::from_bytes(bytes).ok(),
            _ => None,
        }
    }

    /// Whether a peer ID is banned now.
    pub fn is_banned(&self, peer: &PeerId, now: u64) -> bool {
        self.is_target_banned(&BanTarget::peer(peer), now)
    }

    /// Whether an address is banned now.
    pub fn is_address_banned(&self, ip: IpAddr, now: u64) -> bool {
        BanTarget::address(ip).is_some_and(|target| self.is_target_banned(&target, now))
    }

    fn is_target_banned(&self, target: &BanTarget, now: u64) -> bool {
        self.bans
            .get(target)
            .is_some_and(|record| record.until > now)
    }

    /// Forgets bans that have ended, and returns the peer IDs they held.
    pub fn expire(&mut self, now: u64) -> Vec<PeerId> {
        let ended: Vec<BanTarget> = self
            .bans
            .iter()
            .filter(|(_, record)| record.until <= now)
            .map(|(target, _)| target.clone())
            .collect();
        let mut peers = Vec::new();
        for target in ended {
            self.bans.remove(&target);
            if let BanTarget::Peer(bytes) = target
                && let Ok(peer) = PeerId::from_bytes(&bytes)
            {
                peers.push(peer);
            }
        }
        peers
    }

    /// The peer IDs banned now.
    pub fn banned_peers(&self, now: u64) -> Vec<PeerId> {
        self.bans
            .iter()
            .filter(|(_, record)| record.until > now)
            .filter_map(|(target, _)| match target {
                BanTarget::Peer(bytes) => PeerId::from_bytes(bytes).ok(),
                _ => None,
            })
            .collect()
    }

    /// Every ban, for storage.
    pub fn records(&self) -> impl Iterator<Item = (&BanTarget, BanRecord)> {
        self.bans.iter().map(|(target, record)| (target, *record))
    }
}

/// The IP address in a multiaddress, if it has one.
pub fn ip_of(address: &Multiaddr) -> Option<IpAddr> {
    address.iter().find_map(|protocol| match protocol {
        libp2p::multiaddr::Protocol::Ip4(ip) => Some(IpAddr::V4(ip)),
        libp2p::multiaddr::Protocol::Ip6(ip) => Some(IpAddr::V6(ip)),
        _ => None,
    })
}

/// The most inbound connections from one IP address: a home with a few
/// machines behind one address can join the seeds (Q152).
pub const MAX_INBOUND_PER_IP: usize = 4;

/// The most inbound connections from one address group: an IPv4 /24 or an
/// IPv6 /48 (Q152).
pub const MAX_INBOUND_PER_GROUP: usize = 8;

/// How many inbound peers that brought the most are never evicted to make
/// room (Q152).
pub const KEPT_INBOUND: usize = 8;

/// The address group of an IP address: its /24 for IPv4, its /48 for IPv6.
/// An IPv4 address written as IPv6 counts as IPv4.
pub fn group_of(ip: IpAddr) -> [u8; 6] {
    match ip.to_canonical() {
        IpAddr::V4(ip) => {
            let [a, b, c, _] = ip.octets();
            [4, a, b, c, 0, 0]
        }
        IpAddr::V6(ip) => {
            let o = ip.octets();
            [o[0], o[1], o[2], o[3], o[4], o[5]]
        }
    }
}

/// What is known of an inbound peer when slots are full.
#[derive(Clone, Copy, Debug)]
pub struct Slot<K> {
    /// Which peer it is.
    pub key: K,
    /// The IP address it dialed from.
    pub ip: Option<IpAddr>,
    /// See [`Peer::brought`].
    pub brought: u64,
    /// The housekeeping tick at which it connected.
    pub connected_tick: u64,
}

/// Whether a newcomer from `ip` may take an inbound slot beside `inbound`:
/// not more than [`MAX_INBOUND_PER_IP`] from its address, nor more than
/// [`MAX_INBOUND_PER_GROUP`] from its group.
pub fn inbound_allowed<K>(ip: Option<IpAddr>, inbound: &[Slot<K>]) -> bool {
    let Some(ip) = ip.map(|ip| ip.to_canonical()) else {
        return true;
    };
    let same_ip = inbound
        .iter()
        .filter(|slot| slot.ip.map(|other| other.to_canonical()) == Some(ip))
        .count();
    let same_group = inbound
        .iter()
        .filter(|slot| slot.ip.map(group_of) == Some(group_of(ip)))
        .count();
    same_ip < MAX_INBOUND_PER_IP && same_group < MAX_INBOUND_PER_GROUP
}

/// The inbound peer to evict to make room, or `None` if every one is kept:
/// - the [`KEPT_INBOUND`] that brought the most, if they brought anything,
///   are kept;
/// - of the rest, one from the group with the most of them;
/// - in it, the one that brought the least, and of those the newest.
pub fn to_evict<K: Copy>(inbound: &[Slot<K>]) -> Option<K> {
    let mut ranked: Vec<&Slot<K>> = inbound.iter().collect();
    ranked.sort_by_key(|slot| (std::cmp::Reverse(slot.brought), slot.connected_tick));
    let kept = ranked
        .iter()
        .take(KEPT_INBOUND)
        .take_while(|slot| slot.brought > 0)
        .count();
    let rest = &ranked[kept..];
    let size_of = |slot: &Slot<K>| {
        rest.iter()
            .filter(|other| other.ip.map(group_of) == slot.ip.map(group_of))
            .count()
    };
    rest.iter()
        .max_by_key(|slot| {
            (
                size_of(slot),
                std::cmp::Reverse(slot.brought),
                slot.connected_tick,
            )
        })
        .map(|slot| slot.key)
}

/// How many transactions a peer may pass on by gossip at once (Q158).
pub const GOSSIP_TRANSACTION_BURST: usize = 200;
/// And how many a second after that.
pub const GOSSIP_TRANSACTIONS_A_SECOND: usize = 10;

/// A peer's budget of transactions passed on by gossip: each costs this
/// node a signature check, or a few map lookups if it fails sooner (Q158).
#[derive(Clone, Copy, Debug, Default)]
pub struct TransactionBudget {
    left: usize,
    since: Option<Instant>,
}

impl TransactionBudget {
    /// Takes one transaction from the budget at `now`, if any is left.
    pub fn take(&mut self, now: Instant) -> bool {
        let since = *self.since.get_or_insert_with(|| {
            self.left = GOSSIP_TRANSACTION_BURST;
            now
        });
        let earned = now.saturating_duration_since(since).as_millis() as usize
            * GOSSIP_TRANSACTIONS_A_SECOND
            / 1000;
        if earned > 0 {
            self.left = (self.left + earned).min(GOSSIP_TRANSACTION_BURST);
            self.since = Some(
                since
                    + Duration::from_millis((earned * 1000 / GOSSIP_TRANSACTIONS_A_SECOND) as u64),
            );
        }
        if self.left == 0 {
            return false;
        }
        self.left -= 1;
        true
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
    /// Its budget of transactions passed on by gossip (Q158).
    pub transactions: TransactionBudget,
    /// Requests to it that have not been answered.
    pub requests_in_flight: u32,
    /// The housekeeping tick at which it connected.
    pub connected_tick: u64,
    /// When it connected, by the node's clock.
    pub connected_at: u64,
    /// The counts of its connection's bytes.
    pub meter: Option<Arc<Counters>>,
    /// How long it took to answer the last handshake.
    pub answer_time: Option<Duration>,
    /// Bytes a second on the wire, (received, sent), and the counts and
    /// time they were last measured at.
    pub rate: (u64, u64),
    sampled: Option<(u64, u64, Instant)>,
    /// Whether it is left alone for a while after it didn't help with
    /// catching up.
    pub rest: Rest,
    /// Shares and blocks it was the first to bring that were added: what
    /// keeps its slot when inbound slots are full (Q152).
    pub brought: u64,
    /// Whether the last blocks it offered are of newer rules, and this node
    /// can't confirm their work (Q170).
    pub unconfirmed: bool,
}

/// How long a peer that didn't help with catching up rests first. Short,
/// because a peer also refuses before this node's handshake reaches it.
pub const FIRST_REST: Duration = Duration::from_secs(2);

/// The longest a peer that keeps not helping rests.
pub const LONGEST_REST: Duration = Duration::from_secs(60);

/// A peer's rest from helping with catching up (Q148): [`FIRST_REST`] after
/// it didn't help, twice as long after each further time, up to
/// [`LONGEST_REST`], and none once it brings something new. Not helping
/// while it rests already changes nothing, so a burst of refusals counts
/// once.
#[derive(Clone, Debug, Default)]
pub struct Rest {
    length: Option<Duration>,
    until: Option<Instant>,
}

impl Rest {
    /// It refused, answered with nothing new while it claims more, or let a
    /// request run out, at `now`.
    pub fn no_help(&mut self, now: Instant) {
        if self.rests(now) {
            return;
        }
        let length = self
            .length
            .map_or(FIRST_REST, |length| (length * 2).min(LONGEST_REST));
        self.length = Some(length);
        self.until = Some(now + length);
    }

    /// It brought something new.
    pub fn helped(&mut self) {
        *self = Rest::default();
    }

    /// Whether it rests at `now`.
    pub fn rests(&self, now: Instant) -> bool {
        self.until.is_some_and(|until| now < until)
    }

    /// Whether it has helped every time since it last brought something
    /// new: such a peer is chosen before one that has not.
    pub fn is_clean(&self) -> bool {
        self.length.is_none()
    }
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
            transactions: TransactionBudget::default(),
            requests_in_flight: 0,
            connected_tick: 0,
            connected_at: 0,
            meter: None,
            answer_time: None,
            rate: (0, 0),
            sampled: None,
            rest: Rest::default(),
            brought: 0,
            unconfirmed: false,
        }
    }

    /// Measures its bytes a second since the last time.
    pub fn sample_rate(&mut self, now: Instant) {
        let Some(meter) = &self.meter else {
            return;
        };
        let (received, sent) = (meter.received(), meter.sent());
        if let Some((was_received, was_sent, then)) = self.sampled {
            let millis = now.saturating_duration_since(then).as_millis();
            if millis > 0 {
                let per_second = |bytes: u64| {
                    u64::try_from(u128::from(bytes) * 1000 / millis).unwrap_or(u64::MAX)
                };
                self.rate = (
                    per_second(received.saturating_sub(was_received)),
                    per_second(sent.saturating_sub(was_sent)),
                );
            }
        }
        self.sampled = Some((received, sent, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_peer_that_does_not_help_rests_longer_each_time_and_not_at_all_once_it_helps() {
        let start = Instant::now();
        let mut rest = Rest::default();
        assert!(!rest.rests(start) && rest.is_clean());
        rest.no_help(start);
        // A refusal because the handshake was late costs no more than 3 s.
        assert!(rest.rests(start + Duration::from_millis(1_900)));
        assert!(!rest.rests(start + Duration::from_secs(2)));
        assert!(!rest.is_clean());
        let mut now = start;
        let mut lengths = Vec::new();
        for _ in 0..7 {
            now += rest.length.unwrap();
            rest.no_help(now);
            lengths.push(rest.length.unwrap().as_secs());
        }
        assert_eq!(lengths, [4, 8, 16, 32, 60, 60, 60]);
        rest.helped();
        assert!(!rest.rests(now) && rest.is_clean());
        rest.no_help(now);
        assert_eq!(rest.length, Some(FIRST_REST));
    }

    #[test]
    fn sixteen_refusals_at_once_count_once() {
        let start = Instant::now();
        let mut rest = Rest::default();
        for _ in 0..16 {
            rest.no_help(start);
        }
        assert_eq!(rest.length, Some(FIRST_REST));
        assert!(!rest.rests(start + FIRST_REST));
    }

    /// A loopback address of its own for each `n`.
    fn address(n: u16) -> Multiaddr {
        format!("/ip4/127.{}.{}.1/tcp/28280", n / 256, n % 256)
            .parse()
            .unwrap()
    }

    /// A book of a node on loopback, with these seeds.
    fn book_with(seeds: &[Multiaddr]) -> AddressBook {
        AddressBook::new(seeds, &[address(9_999)], Vec::new())
    }

    fn at(text: &str) -> Multiaddr {
        text.parse().unwrap()
    }

    #[test]
    fn what_each_address_is_to_the_book() {
        use std::net::{Ipv4Addr, Ipv6Addr};
        let v4 = |a, b, c, d| IpAddr::V4(Ipv4Addr::new(a, b, c, d));
        assert_eq!(reach_of(v4(192, 0, 2, 1)), Reach::Public);
        assert_eq!(reach_of(v4(127, 3, 0, 1)), Reach::Loopback);
        for local in [v4(10, 0, 0, 1), v4(172, 31, 0, 1), v4(192, 168, 0, 1)] {
            assert_eq!(reach_of(local), Reach::Local);
        }
        assert_eq!(reach_of(v4(169, 254, 0, 1)), Reach::Local);
        assert_eq!(reach_of(v4(100, 64, 0, 1)), Reach::Local);
        assert_eq!(reach_of(v4(100, 128, 0, 1)), Reach::Public);
        for never in [
            v4(0, 0, 0, 0),
            v4(0, 1, 2, 3),
            v4(224, 0, 0, 1),
            v4(255, 255, 255, 255),
        ] {
            assert_eq!(reach_of(never), Reach::Never);
        }
        let v6 = |first| IpAddr::V6(Ipv6Addr::new(first, 0, 0, 0, 0, 0, 0, 1));
        assert_eq!(reach_of(v6(0x2001)), Reach::Public);
        assert_eq!(reach_of(v6(0xfd12)), Reach::Local);
        assert_eq!(reach_of(v6(0xfe80)), Reach::Local);
        assert_eq!(reach_of(v6(0xff02)), Reach::Never);
        assert_eq!(reach_of("::1".parse().unwrap()), Reach::Loopback);
        assert_eq!(reach_of("::ffff:192.0.2.1".parse().unwrap()), Reach::Public);
        // Groups: /16, /32, and a local address alone.
        let group = |text: &str| book_group(text.parse().unwrap());
        assert_eq!(group("192.0.2.1"), group("192.0.2.200"));
        assert_ne!(group("192.0.2.1"), group("198.51.100.1"));
        assert_eq!(group("2001:db8:1::1"), group("2001:db8:ffff::1"));
        assert_ne!(group("127.0.0.1"), group("127.0.0.2"));
    }

    #[test]
    fn a_node_on_the_internet_learns_only_public_addresses() {
        let mut book = AddressBook::new(&[at("/ip4/198.51.100.1/tcp/28280")], &[], Vec::new());
        assert!(book.learn(&at("/ip4/192.0.2.1/tcp/28280"), None));
        assert!(!book.learn(&at("/ip4/127.0.0.1/tcp/28280"), None));
        let private = std::net::Ipv4Addr::new(10, 0, 0, 1);
        assert!(!book.learn(&at(&format!("/ip4/{private}/tcp/28280")), None));
        assert!(!book.learn(&at("/ip4/0.0.0.0/tcp/28280"), None));
    }

    #[test]
    fn an_ip_a_group_and_a_source_have_limits() {
        let mut book = AddressBook::new(&[], &[], Vec::new());
        let source: IpAddr = "198.51.100.7".parse().unwrap();
        // Two of one IP.
        assert!(book.learn(&at("/ip4/192.0.2.1/tcp/1"), Some(source)));
        assert!(book.learn(&at("/ip4/192.0.2.1/tcp/2"), Some(source)));
        assert!(!book.learn(&at("/ip4/192.0.2.1/tcp/3"), Some(source)));
        // Thirty-two of one /16.
        for host in 2..=31 {
            assert!(book.learn(&at(&format!("/ip4/192.0.2.{host}/tcp/1")), None));
        }
        assert!(!book.learn(&at("/ip4/192.0.2.100/tcp/1"), None));
        // Sixty-four from one source's group, here IPv6 /32s of their own, in the
        // documentation range 3fff::/20.
        // A peer in the same /16 as the first source.
        let other: IpAddr = "198.51.100.8".parse().unwrap();
        for net in 0..62u16 {
            let address = at(&format!("/ip6/3fff:{net:x}::1/tcp/1"));
            assert!(book.learn(&address, Some(other)), "{net}");
        }
        assert!(!book.learn(&at("/ip6/3fff:ff::1/tcp/1"), Some(other)));
        assert!(book.learn(&at("/ip6/3fff:ff::1/tcp/1"), None));
    }

    #[test]
    fn a_full_book_makes_room_and_keeps_its_seeds_and_peers() {
        let seed = address(0);
        let mut book = book_with(std::slice::from_ref(&seed));
        for n in 1..MAX_KNOWN_ADDRESSES as u16 {
            assert!(book.learn(&address(n), None));
        }
        book.connected(&address(1), 50);
        assert_eq!(book.records().count(), MAX_KNOWN_ADDRESSES);
        for n in 1_000..1_500 {
            assert!(book.learn(&address(n), None));
        }
        assert_eq!(book.records().count(), MAX_KNOWN_ADDRESSES);
        let kept: Vec<String> = book.records().map(|(text, _)| text.clone()).collect();
        assert!(kept.contains(&seed.to_string()));
        assert!(kept.contains(&address(1).to_string()));
        assert!(kept.contains(&address(1_499).to_string()));
    }

    #[test]
    fn a_stored_book_passes_the_same_checks() {
        let stored: Vec<(String, AddressRecord)> = (1..=5)
            .map(|port| {
                (
                    format!("/ip4/192.0.2.1/tcp/{port}"),
                    AddressRecord::default(),
                )
            })
            .chain([("/ip4/0.0.0.0/tcp/1".to_string(), AddressRecord::default())])
            .collect();
        let book = AddressBook::new(&[], &[], stored);
        assert_eq!(book.records().count(), 2);
    }

    #[test]
    fn a_ban_stored_before_by_hand_was_kept_still_reads() {
        let old = sc_primitives::encode(&1_234_u64);
        assert_eq!(
            BanRecord::decode(&old),
            Some(BanRecord {
                until: 1_234,
                by_hand: false
            })
        );
        let new = sc_primitives::encode(&BanRecord {
            until: 9,
            by_hand: true,
        });
        assert_eq!(
            BanRecord::decode(&new),
            Some(BanRecord {
                until: 9,
                by_hand: true
            })
        );
        assert_eq!(BanRecord::decode(&[1, 2, 3]), None);
    }

    #[test]
    fn a_ban_by_hand_says_so_and_can_be_lifted() {
        let peer = PeerId::random();
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        let mut bans = Bans::new(Vec::new());
        bans.ban_for(&peer, Some(ip), 1_000, true);
        assert!(bans.records().all(|(_, record)| record.by_hand));
        assert_eq!(bans.records().count(), 2);
        assert_eq!(bans.lift(&BanTarget::peer(&peer)), Some(peer));
        assert!(!bans.is_banned(&peer, 1_001));
        assert!(bans.is_address_banned(ip, 1_001));
        assert_eq!(bans.lift(&BanTarget::address(ip).unwrap()), None);
        assert!(!bans.is_address_banned(ip, 1_001));
        assert_eq!(bans.lift(&BanTarget::peer(&peer)), None);
    }

    #[test]
    fn a_ban_lasts_24_hours() {
        let peer = PeerId::random();
        let mut bans = Bans::new(Vec::new());
        bans.ban(&peer, None, 1_000);
        assert!(bans.is_banned(&peer, 1_000 + BAN_SECONDS - 1));
        assert!(!bans.is_banned(&peer, 1_000 + BAN_SECONDS));
        assert_eq!(bans.expire(1_000 + BAN_SECONDS), vec![peer]);
        assert_eq!(bans.records().count(), 0);
    }

    #[test]
    fn a_ban_covers_the_ipv4_address_the_peer_came_from() {
        let mut bans = Bans::new(Vec::new());
        let ip: IpAddr = "192.0.2.7".parse().unwrap();
        bans.ban(&PeerId::random(), Some(ip), 1_000);
        assert!(bans.is_address_banned(ip, 1_001));
        // Written as IPv6, it is the same address.
        assert!(bans.is_address_banned("::ffff:192.0.2.7".parse().unwrap(), 1_001));
        assert!(!bans.is_address_banned("192.0.2.8".parse().unwrap(), 1_001));
        assert!(!bans.is_address_banned(ip, 1_000 + BAN_SECONDS));
    }

    #[test]
    fn a_ban_covers_the_ipv6_slash_64_the_peer_came_from() {
        let mut bans = Bans::new(Vec::new());
        bans.ban(
            &PeerId::random(),
            Some("2001:db8:1:2::5".parse().unwrap()),
            1_000,
        );
        assert!(bans.is_address_banned("2001:db8:1:2:ffff::9".parse().unwrap(), 1_001));
        assert!(!bans.is_address_banned("2001:db8:1:3::5".parse().unwrap(), 1_001));
    }

    fn slot(key: u32, ip: &str, brought: u64, connected_tick: u64) -> Slot<u32> {
        Slot {
            key,
            ip: Some(ip.parse().unwrap()),
            brought,
            connected_tick,
        }
    }

    #[test]
    fn inbound_slots_are_limited_by_address_and_group() {
        let three: Vec<_> = (1..=3).map(|key| slot(key, "192.0.2.1", 0, 0)).collect();
        assert!(inbound_allowed(Some("192.0.2.1".parse().unwrap()), &three));
        let four: Vec<_> = (1..=4).map(|key| slot(key, "192.0.2.1", 0, 0)).collect();
        assert!(!inbound_allowed(Some("192.0.2.1".parse().unwrap()), &four));
        assert!(!inbound_allowed(
            Some("::ffff:192.0.2.1".parse().unwrap()),
            &four
        ));
        assert!(inbound_allowed(Some("192.0.2.2".parse().unwrap()), &four));
        let group: Vec<_> = (1..=8)
            .map(|host| slot(host, &format!("192.0.2.{host}"), 0, 0))
            .collect();
        assert!(!inbound_allowed(
            Some("192.0.2.200".parse().unwrap()),
            &group
        ));
        assert!(inbound_allowed(
            Some("203.0.113.1".parse().unwrap()),
            &group
        ));
        let v6: Vec<_> = (1..=8)
            .map(|host| slot(host, &format!("2001:db8:1:{host}::1"), 0, 0))
            .collect();
        assert!(!inbound_allowed(
            Some("2001:db8:1:99::1".parse().unwrap()),
            &v6
        ));
        assert!(inbound_allowed(Some("2001:db8:2::1".parse().unwrap()), &v6));
    }

    #[test]
    fn the_newest_of_the_largest_group_is_evicted_and_helpers_are_kept() {
        let inbound = [
            slot(1, "192.0.2.1", 0, 1),
            slot(2, "192.0.2.2", 0, 5),
            slot(3, "192.0.2.3", 0, 3),
            slot(4, "198.51.100.1", 0, 9),
        ];
        assert_eq!(to_evict(&inbound), Some(2));
        // One that brought something is kept, though its group is largest.
        let inbound = [
            slot(1, "192.0.2.1", 0, 1),
            slot(2, "192.0.2.2", 3, 5),
            slot(4, "198.51.100.1", 0, 9),
        ];
        assert_eq!(to_evict(&inbound), Some(4));
        // Helpers are kept, up to eight; then the rest are judged.
        let helpers: Vec<_> = (1..=9)
            .map(|host| slot(host, &format!("192.0.2.{host}"), 10 + u64::from(host), 0))
            .collect();
        assert_eq!(to_evict(&helpers), Some(1));
        assert_eq!(to_evict(&helpers[1..]), None);
    }

    #[test]
    fn a_loopback_address_is_never_banned() {
        let mut bans = Bans::new(Vec::new());
        let peer = PeerId::random();
        bans.ban(&peer, Some("127.0.0.1".parse().unwrap()), 1_000);
        bans.ban(&PeerId::random(), Some("::1".parse().unwrap()), 1_000);
        assert!(!bans.is_address_banned("127.0.0.1".parse().unwrap(), 1_001));
        assert!(!bans.is_address_banned("127.0.0.2".parse().unwrap(), 1_001));
        assert!(!bans.is_address_banned("::1".parse().unwrap(), 1_001));
        // The peer ID is banned all the same.
        assert!(bans.is_banned(&peer, 1_001));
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
        let mut book = book_with(&[]);
        book.learn(&address(1), None);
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
        let mut book = book_with(&[address(1)]);
        book.learn(&address(2), None);
        for _ in 0..MAX_DIAL_FAILURES {
            book.failed(&address(1), 0);
            book.failed(&address(2), 0);
        }
        let kept: Vec<_> = book.records().map(|(text, _)| text.clone()).collect();
        assert_eq!(kept, vec![address(1).to_string()]);
    }

    #[test]
    fn the_anchor_is_kept_while_it_fails_and_is_stored() {
        let mut book = book_with(&[address(1)]);
        book.learn(&address(2), None);
        book.learn(&address(3), None);
        book.set_anchor(Some(&address(2)));
        for _ in 0..2 * MAX_DIAL_FAILURES {
            book.failed(&address(2), 0);
            book.failed(&address(3), 0);
        }
        let (anchor, record) = book.anchor().unwrap();
        assert_eq!(anchor, address(2));
        assert_eq!(record.failures, 2 * MAX_DIAL_FAILURES);
        assert!(!book.may_dial(&address(2), 1) && book.may_dial(&address(1), 1));

        let stored: Vec<_> = book
            .records()
            .map(|(text, record)| {
                let bytes = sc_primitives::encode(record);
                (text.clone(), AddressRecord::decode(&bytes).unwrap())
            })
            .collect();
        let again = AddressBook::new(&[address(1)], &[address(9_999)], stored.clone());
        assert_eq!(again.anchor().unwrap().0, address(2));
        // An anchor that is a seed now is one no longer.
        let seeded = AddressBook::new(&[address(2)], &[address(9_999)], stored);
        assert!(seeded.anchor().is_none());

        book.set_anchor(Some(&address(1)));
        assert_eq!(book.anchor().unwrap().0, address(1), "one at a time");
        book.set_anchor(None);
        assert!(book.anchor().is_none());
    }

    #[test]
    fn an_address_on_the_machine_of_a_seed_is_no_anchor() {
        let book = book_with(&[address(1)]);
        let other_port = address(1).to_string().replace("28280", "28281");
        assert!(!book.may_be_anchor(&address(1)));
        assert!(!book.may_be_anchor(&other_port.parse().unwrap()));
        assert!(book.may_be_anchor(&address(2)));
    }

    #[test]
    fn an_address_stored_before_anchors_is_read() {
        let old = sc_primitives::encode(&(7u64, 3u32));
        assert_eq!(
            AddressRecord::decode(&old),
            Some(AddressRecord {
                last_connected: 7,
                failures: 3,
                anchor: false
            })
        );
        assert_eq!(AddressRecord::decode(&old[..5]), None);
    }

    #[test]
    fn the_book_holds_at_most_1000_addresses() {
        let mut book = book_with(&[]);
        for port in 0..1_100 {
            book.learn(&address(port), None);
        }
        assert_eq!(book.records().count(), MAX_KNOWN_ADDRESSES);
    }

    #[test]
    fn the_most_recently_connected_addresses_are_shared_first() {
        let mut book = book_with(&[]);
        for port in 1..=3 {
            book.learn(&address(port), None);
        }
        book.connected(&address(2), 50);
        book.connected(&address(3), 10);
        assert_eq!(
            book.to_share(2),
            vec![address(2).to_string(), address(3).to_string()]
        );
    }
}
