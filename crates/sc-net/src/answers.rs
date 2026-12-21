//! When the answers to peers' requests go (DECISIONS.md, Q158).
//!
//! Two limits, both fair between peers:
//!
//! - **A rate for each peer**, with or without an upload limit:
//!   [`PEER_ANSWER_RATE`] bytes a second of answers of every kind. A peer
//!   that asks for more waits, and past [`MOST_HELD_BACK`] it is refused.
//!   So no peer can make a node send without end, whatever it asks for.
//! - **The upload limit**, if the person running the node set one, shared
//!   by start-time fair queuing. Each answer gets a tag: the later of the
//!   tag of the answer sent last and the end of its peer's previous answer,
//!   counted in bytes. Answers go in the order of their tags at the limit's
//!   rate. A peer that asks again and again pushes its own tags ever later,
//!   so it waits behind everyone else, and it is the one refused once its
//!   answer would wait past [`MOST_HELD_BACK`]. A newcomer's first answer
//!   goes after at most one answer of each other peer.
//!
//! Handshakes and peer lists are not answered through here.

use std::collections::HashMap;
use std::hash::Hash;
use std::time::{Duration, Instant};

use crate::traffic::MOST_HELD_BACK;

/// The bytes a second of answers each peer may have, with or without an
/// upload limit. A node catching up asks one peer at a time for headers and
/// share chains, and blocks are small on the test network: this lets it
/// fetch a month of chain from one peer in about a quarter of an hour.
pub const PEER_ANSWER_RATE: u64 = 256 * 1024;

/// The most answers of one peer that wait at once. Each keeps a stream of
/// the peer's open, and libp2p allows a few dozen.
pub const MOST_WAITING_PER_PEER: usize = 32;

/// What becomes of an answer offered.
#[derive(Debug, PartialEq, Eq)]
pub enum Offer<T> {
    /// It goes now.
    Now(T),
    /// It waits; [`Answers::due`] gives it back when its time comes.
    Later,
    /// It would wait too long, and is to be refused.
    Refused(T),
}

#[derive(Clone, Copy, Debug)]
struct Lane {
    /// The end of the peer's latest answer, in the upload limit's bytes.
    finish: u128,
    /// When the peer's own rate lets its next answer go.
    next_free: Instant,
    /// How many of its answers wait.
    waiting: usize,
}

#[derive(Debug)]
struct Waiting<K, T> {
    peer: K,
    tag: u128,
    not_before: Instant,
    size: usize,
    item: T,
}

/// The answers waiting to go, and the limits they keep to.
#[derive(Debug)]
pub struct Answers<K, T> {
    limit: Option<u64>,
    /// When the upload limit lets the next answer go.
    link_free: Instant,
    /// The tag of the answer sent last.
    virtual_time: u128,
    lanes: HashMap<K, Lane>,
    queue: Vec<Waiting<K, T>>,
}

/// How long `bytes` take at `rate` bytes a second.
fn time_for(bytes: u128, rate: u64) -> Duration {
    Duration::from_nanos(
        u64::try_from(bytes * 1_000_000_000 / u128::from(rate.max(1))).unwrap_or(u64::MAX),
    )
}

impl<K: Copy + Eq + Hash, T> Answers<K, T> {
    /// No answers waiting, and no upload limit.
    pub fn new(now: Instant) -> Answers<K, T> {
        Answers {
            limit: None,
            link_free: now,
            virtual_time: 0,
            lanes: HashMap::new(),
            queue: Vec::new(),
        }
    }

    /// Sets the upload limit in bytes a second. `None` or zero: no limit.
    pub fn set_limit(&mut self, limit: Option<u64>, now: Instant) {
        self.limit = limit.filter(|limit| *limit > 0);
        self.link_free = now;
    }

    /// Whether `peer` already has as much waiting as it may: its next
    /// answer would be refused whatever its size, so it need not be built.
    pub fn over(&self, peer: &K, now: Instant) -> bool {
        self.lanes.get(peer).is_some_and(|lane| {
            lane.next_free.saturating_duration_since(now) > MOST_HELD_BACK
                || lane.waiting >= MOST_WAITING_PER_PEER
        })
    }

    /// Offers an answer of `size` bytes to `peer`.
    pub fn offer(&mut self, peer: K, size: usize, item: T, now: Instant) -> Offer<T> {
        let lane = *self.lanes.entry(peer).or_insert(Lane {
            finish: 0,
            next_free: now,
            waiting: 0,
        });
        let not_before = lane.next_free.max(now);
        if not_before.saturating_duration_since(now) > MOST_HELD_BACK
            || lane.waiting >= MOST_WAITING_PER_PEER
        {
            return Offer::Refused(item);
        }
        let bytes = size as u128;
        let tag = lane.finish.max(self.virtual_time);
        let mut goes_now = not_before <= now;
        if let Some(limit) = self.limit {
            let ahead: u128 = self
                .queue
                .iter()
                .filter(|waiting| waiting.tag <= tag)
                .map(|waiting| waiting.size as u128)
                .sum();
            let wait = self.link_free.saturating_duration_since(now) + time_for(ahead, limit);
            if wait > MOST_HELD_BACK {
                return Offer::Refused(item);
            }
            goes_now &= self.link_free <= now && ahead == 0;
        }
        let lane = self.lanes.get_mut(&peer).expect("inserted above");
        lane.finish = tag + bytes;
        lane.next_free = not_before + time_for(bytes, PEER_ANSWER_RATE);
        if goes_now {
            self.sent(tag, bytes, now);
            return Offer::Now(item);
        }
        lane.waiting += 1;
        self.queue.push(Waiting {
            peer,
            tag,
            not_before,
            size,
            item,
        });
        Offer::Later
    }

    fn sent(&mut self, tag: u128, bytes: u128, now: Instant) {
        if let Some(limit) = self.limit {
            self.link_free = self.link_free.max(now) + time_for(bytes, limit);
            self.virtual_time = self.virtual_time.max(tag);
        }
    }

    /// The answers whose time has come, in the order they go.
    pub fn due(&mut self, now: Instant) -> Vec<T> {
        let mut due = Vec::new();
        loop {
            if self.limit.is_some() && self.link_free > now {
                break;
            }
            let next = self
                .queue
                .iter()
                .enumerate()
                .filter(|(_, waiting)| waiting.not_before <= now)
                .min_by_key(|(_, waiting)| waiting.tag)
                .map(|(index, _)| index);
            let Some(index) = next else {
                break;
            };
            let waiting = self.queue.remove(index);
            if let Some(lane) = self.lanes.get_mut(&waiting.peer) {
                lane.waiting = lane.waiting.saturating_sub(1);
            }
            self.sent(waiting.tag, waiting.size as u128, now);
            due.push(waiting.item);
        }
        due
    }

    /// When the next waiting answer may go, if any waits.
    pub fn wake_at(&self) -> Option<Instant> {
        let earliest = self.queue.iter().map(|waiting| waiting.not_before).min()?;
        Some(match self.limit {
            Some(_) => earliest.max(self.link_free),
            None => earliest,
        })
    }

    /// Drops a peer that is gone, and its waiting answers.
    pub fn forget(&mut self, peer: &K) {
        self.lanes.remove(peer);
        self.queue.retain(|waiting| waiting.peer != *peer);
    }

    /// How many answers wait.
    pub fn waiting(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sent<T>(offer: Offer<T>) -> bool {
        matches!(offer, Offer::Now(_))
    }

    #[test]
    fn without_a_limit_each_peer_keeps_to_its_own_rate() {
        let now = Instant::now();
        let mut answers: Answers<u8, u32> = Answers::new(now);
        let second = PEER_ANSWER_RATE as usize;
        // A second's worth goes now; the next waits a second.
        assert!(sent(answers.offer(1, second, 0, now)));
        assert_eq!(answers.offer(1, 100, 1, now), Offer::Later);
        // Another peer is not held back by the first.
        assert!(sent(answers.offer(2, second, 2, now)));
        assert_eq!(answers.due(now), Vec::<u32>::new());
        assert_eq!(answers.wake_at(), Some(now + Duration::from_secs(1)));
        assert_eq!(answers.due(now + Duration::from_secs(1)), vec![1]);
        // Fifteen seconds of answers wait; the next is refused.
        for i in 0..14 {
            assert_eq!(answers.offer(1, second, 10 + i, now), Offer::Later);
        }
        assert_eq!(answers.offer(1, second, 99, now), Offer::Refused(99));
        assert!(answers.over(&1, now));
        assert!(!answers.over(&2, now));
    }

    #[test]
    fn under_a_limit_a_newcomer_goes_before_a_peer_that_keeps_asking() {
        let now = Instant::now();
        let mut answers: Answers<u8, u32> = Answers::new(now);
        answers.set_limit(Some(10_000), now);
        // The hog asks for forty answers of 5,000 bytes: half a second
        // each at the limit.
        assert!(sent(answers.offer(1, 5_000, 0, now)));
        let mut refused = 0;
        for i in 1..40 {
            match answers.offer(1, 5_000, i, now) {
                Offer::Later => {}
                Offer::Refused(_) => refused += 1,
                Offer::Now(_) => panic!("past the limit"),
            }
        }
        assert!(refused > 0, "the hog keeps to 15 s of the limit");
        // The newcomer's answer goes next.
        assert_eq!(answers.offer(2, 5_000, 100, now), Offer::Later);
        let half = Duration::from_millis(500);
        assert_eq!(answers.due(now + half), vec![100]);
        assert_eq!(answers.due(now + 2 * half), vec![1]);
    }

    #[test]
    fn under_a_limit_two_busy_peers_take_turns() {
        let now = Instant::now();
        let mut answers: Answers<u8, u32> = Answers::new(now);
        answers.set_limit(Some(1_000), now);
        for i in 0..4 {
            let _ = answers.offer(1, 100, 10 + i, now);
            let _ = answers.offer(2, 100, 20 + i, now);
        }
        let mut order = Vec::new();
        for step in 0..=10 {
            order.extend(answers.due(now + Duration::from_millis(100 * step)));
        }
        assert_eq!(order, vec![20, 11, 21, 12, 22, 13, 23]);
    }

    #[test]
    fn a_peer_has_a_few_dozen_answers_waiting_at_most() {
        let now = Instant::now();
        let mut answers: Answers<u8, u32> = Answers::new(now);
        answers.set_limit(Some(1_000_000), now);
        assert!(sent(answers.offer(1, 1_000_000, 0, now)));
        for i in 0..MOST_WAITING_PER_PEER as u32 {
            assert_eq!(answers.offer(1, 1, i, now), Offer::Later);
        }
        assert_eq!(answers.offer(1, 1, 99, now), Offer::Refused(99));
        answers.forget(&1);
        assert_eq!(answers.waiting(), 0);
    }
}
