//! What the node sends and receives: for the person who runs it, never for
//! other nodes.
//!
//! Two kinds of count:
//!
//! - **Bytes on the wire**, counted on each TCP connection below the
//!   encryption: everything, overhead included. These give each peer's
//!   bytes a second and the node's totals.
//! - **Bytes by kind**, counted where the node handles a message: new
//!   shares, new blocks, transfers, and catch-up (answers to nodes that are
//!   catching up, and the answers this node gets while it catches up). The
//!   rest of the wire is the handshake, peer lists, encryption and gossip's
//!   own messages. What gossip passes on to other peers is counted as the
//!   message's size times the peers it goes to, which is close but not
//!   exact.
//!
//! The totals are kept in quarter hours for two days, so that a program can
//! sum them from its own midnight, whatever its time zone.

use std::collections::{HashMap, VecDeque};
use std::io;
use std::net::SocketAddr;
use std::pin::Pin;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::task::{Context, Poll};
use std::time::{Duration, Instant};

use futures::{AsyncRead, AsyncWrite};

/// How long one stored total covers, in seconds.
pub const SLICE_SECONDS: u64 = 15 * 60;
/// How many slices are kept: two days.
pub const SLICES: usize = 2 * 24 * 4;
/// The longest an answer to a catch-up request waits for the upload limit.
/// Past that it is refused, and the peer asks another node: it waits 30
/// seconds for an answer.
pub const MOST_HELD_BACK: Duration = Duration::from_secs(15);

/// Bytes each way on some connections.
#[derive(Debug, Default)]
pub struct Counters {
    received: AtomicU64,
    sent: AtomicU64,
}

impl Counters {
    /// Bytes received so far.
    pub fn received(&self) -> u64 {
        self.received.load(Ordering::Relaxed)
    }

    /// Bytes sent so far.
    pub fn sent(&self) -> u64 {
        self.sent.load(Ordering::Relaxed)
    }
}

/// Which side opened a connection, and the other end's address: how a
/// connection counted by the transport is found again once libp2p reports
/// it.
type Key = (bool, SocketAddr);

/// The counters of every connection, and of all of them together.
#[derive(Clone, Debug, Default)]
pub struct Meter {
    total: Arc<Counters>,
    open: Arc<Mutex<HashMap<Key, Weak<Counters>>>>,
}

impl Meter {
    /// Bytes each way on every connection since the node started.
    pub fn total(&self) -> &Counters {
        &self.total
    }

    /// Wraps a new connection, so that what passes is counted.
    pub fn count<S>(&self, stream: S, dialed: bool, remote: Option<SocketAddr>) -> Counted<S> {
        let own = Arc::new(Counters::default());
        if let Some(remote) = remote {
            let mut open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
            open.retain(|_, counters| counters.strong_count() > 0);
            open.insert((dialed, remote), Arc::downgrade(&own));
        }
        Counted {
            stream,
            own,
            total: Arc::clone(&self.total),
        }
    }

    /// The counters of the connection that `dialed` and `remote` describe,
    /// while it is open.
    pub fn find(&self, dialed: bool, remote: Option<SocketAddr>) -> Option<Arc<Counters>> {
        let open = self.open.lock().unwrap_or_else(PoisonError::into_inner);
        open.get(&(dialed, remote?)).and_then(Weak::upgrade)
    }
}

/// A connection whose bytes are counted.
#[derive(Debug)]
pub struct Counted<S> {
    stream: S,
    own: Arc<Counters>,
    total: Arc<Counters>,
}

impl<S> Counted<S> {
    fn received(&self, bytes: usize) {
        let bytes = bytes as u64;
        self.own.received.fetch_add(bytes, Ordering::Relaxed);
        self.total.received.fetch_add(bytes, Ordering::Relaxed);
    }

    fn sent(&self, bytes: usize) {
        let bytes = bytes as u64;
        self.own.sent.fetch_add(bytes, Ordering::Relaxed);
        self.total.sent.fetch_add(bytes, Ordering::Relaxed);
    }
}

impl<S: AsyncRead + Unpin> AsyncRead for Counted<S> {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut [u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.stream).poll_read(cx, buf);
        if let Poll::Ready(Ok(read)) = &poll {
            this.received(*read);
        }
        poll
    }
}

impl<S: AsyncWrite + Unpin> AsyncWrite for Counted<S> {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        let this = self.get_mut();
        let poll = Pin::new(&mut this.stream).poll_write(cx, buf);
        if let Poll::Ready(Ok(written)) = &poll {
            this.sent(*written);
        }
        poll
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_flush(cx)
    }

    fn poll_close(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        Pin::new(&mut self.get_mut().stream).poll_close(cx)
    }
}

/// What a message was about.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// New shares, and a single share asked for because something new
    /// needs it.
    Shares,
    /// New blocks, and a single block asked for likewise.
    Blocks,
    /// Transfers waiting for a block.
    Transfers,
    /// Headers, share chains and batches of blocks or shares: catching up.
    CatchUp,
}

const KINDS: usize = 4;

impl Kind {
    fn index(self) -> usize {
        match self {
            Kind::Shares => 0,
            Kind::Blocks => 1,
            Kind::Transfers => 2,
            Kind::CatchUp => 3,
        }
    }
}

/// Bytes each way: on the wire, and for each kind.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Bytes {
    /// On the wire: (received, sent).
    pub wire: (u64, u64),
    /// For shares, blocks, transfers and catch-up, in that order:
    /// (received, sent).
    pub kinds: [(u64, u64); KINDS],
}

impl Bytes {
    fn minus(&self, earlier: &Bytes) -> Bytes {
        let less =
            |a: (u64, u64), b: (u64, u64)| (a.0.saturating_sub(b.0), a.1.saturating_sub(b.1));
        let mut kinds = [(0, 0); KINDS];
        for (i, kind) in kinds.iter_mut().enumerate() {
            *kind = less(self.kinds[i], earlier.kinds[i]);
        }
        Bytes {
            wire: less(self.wire, earlier.wire),
            kinds,
        }
    }

    fn plus(&mut self, other: &Bytes) {
        self.wire.0 += other.wire.0;
        self.wire.1 += other.wire.1;
        for (mine, theirs) in self.kinds.iter_mut().zip(other.kinds) {
            mine.0 += theirs.0;
            mine.1 += theirs.1;
        }
    }
}

/// One stored quarter hour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slice {
    /// When it begins, in seconds since 1970, a multiple of
    /// [`SLICE_SECONDS`].
    pub begins: u64,
    /// What passed in it.
    pub bytes: Bytes,
}

/// The node's traffic: totals by kind, quarter hours, and the upload limit.
#[derive(Debug)]
pub struct Traffic {
    meter: Meter,
    kinds: [(u64, u64); KINDS],
    slices: VecDeque<Slice>,
    /// The totals when the current slice began.
    slice_start: Bytes,
    /// The totals at the last sample, and when it was taken.
    sampled: (Bytes, Instant),
    /// Bytes a second each way over the last sample.
    rate: (u64, u64),
    limit: Option<u64>,
    /// When the upload limit lets the next held-back answer go.
    next_free: Instant,
}

impl Traffic {
    /// Counts on `meter`'s connections.
    pub fn new(meter: Meter, now: Instant) -> Traffic {
        Traffic {
            meter,
            kinds: [(0, 0); KINDS],
            slices: VecDeque::new(),
            slice_start: Bytes::default(),
            sampled: (Bytes::default(), now),
            rate: (0, 0),
            limit: None,
            next_free: now,
        }
    }

    /// The meter of the node's connections.
    pub fn meter(&self) -> &Meter {
        &self.meter
    }

    /// Counts a message received.
    pub fn received(&mut self, kind: Kind, bytes: usize) {
        self.kinds[kind.index()].0 += bytes as u64;
    }

    /// Counts a message sent.
    pub fn sent(&mut self, kind: Kind, bytes: usize) {
        self.kinds[kind.index()].1 += bytes as u64;
    }

    /// Everything since the node started.
    pub fn totals(&self) -> Bytes {
        Bytes {
            wire: (self.meter.total.received(), self.meter.total.sent()),
            kinds: self.kinds,
        }
    }

    /// Bytes a second each way on the wire, over the last few seconds.
    pub fn rate(&self) -> (u64, u64) {
        self.rate
    }

    /// Takes a sample: the rate since the last one, and the quarter hour.
    /// `seconds` is the clock's time since 1970.
    pub fn sample(&mut self, now: Instant, seconds: u64) {
        let totals = self.totals();
        let millis = now.saturating_duration_since(self.sampled.1).as_millis();
        if millis >= 1000 {
            let delta = totals.minus(&self.sampled.0);
            let per_second =
                |bytes: u64| u64::try_from(u128::from(bytes) * 1000 / millis).unwrap_or(u64::MAX);
            self.rate = (per_second(delta.wire.0), per_second(delta.wire.1));
            self.sampled = (totals, now);
        }
        let begins = seconds - seconds % SLICE_SECONDS;
        match self.slices.back_mut() {
            Some(slice) if slice.begins == begins => slice.bytes = totals.minus(&self.slice_start),
            _ => {
                // A new quarter hour begins with what has passed since the
                // last sample: close enough, and nothing is lost.
                if let Some(slice) = self.slices.back_mut() {
                    slice.bytes = totals.minus(&self.slice_start);
                }
                self.slice_start = totals;
                self.slices.push_back(Slice {
                    begins,
                    bytes: Bytes::default(),
                });
                while self.slices.len() > SLICES {
                    self.slices.pop_front();
                }
            }
        }
    }

    /// The stored quarter hours, oldest first.
    pub fn slices(&self) -> impl Iterator<Item = &Slice> {
        self.slices.iter()
    }

    /// What passed from `since` (seconds since 1970) on, by whole quarter
    /// hours.
    pub fn since(&self, since: u64) -> Bytes {
        let mut sum = Bytes::default();
        for slice in self.slices.iter().filter(|slice| slice.begins >= since) {
            sum.plus(&slice.bytes);
        }
        sum
    }

    /// The upload limit for answers to catch-up requests, in bytes a
    /// second, or `None` for no limit.
    pub fn limit(&self) -> Option<u64> {
        self.limit
    }

    /// Sets the upload limit. Zero means no limit.
    pub fn set_limit(&mut self, limit: Option<u64>, now: Instant) {
        self.limit = limit.filter(|limit| *limit > 0);
        self.next_free = now;
    }

    /// When an answer of `bytes` to a catch-up request may go: now, a
    /// moment later, or `None` if it would wait longer than
    /// [`MOST_HELD_BACK`] and is to be refused.
    pub fn when_to_answer(&mut self, bytes: usize, now: Instant) -> Option<Instant> {
        let Some(limit) = self.limit else {
            return Some(now);
        };
        let start = self.next_free.max(now);
        if start.saturating_duration_since(now) > MOST_HELD_BACK {
            return None;
        }
        self.next_free = start
            + Duration::from_nanos(
                u64::try_from(bytes as u128 * 1_000_000_000 / u128::from(limit))
                    .unwrap_or(u64::MAX),
            );
        Some(start)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures::AsyncWriteExt;
    use futures::io::Cursor;

    #[test]
    fn a_connection_counts_for_itself_and_for_the_total() {
        let meter = Meter::default();
        let remote: SocketAddr = "192.0.2.1:7333".parse().unwrap();
        let mut stream = meter.count(Cursor::new(Vec::new()), true, Some(remote));
        futures::executor::block_on(stream.write_all(b"hello")).unwrap();
        let own = meter.find(true, Some(remote)).unwrap();
        assert_eq!((own.sent(), own.received()), (5, 0));
        assert_eq!(meter.total().sent(), 5);
        assert!(meter.find(false, Some(remote)).is_none());
        drop(stream);
        drop(own);
        assert!(meter.find(true, Some(remote)).is_none());
        assert_eq!(meter.total().sent(), 5);
    }

    #[test]
    fn quarter_hours_hold_what_passed_in_them() {
        let start = Instant::now();
        let mut traffic = Traffic::new(Meter::default(), start);
        traffic.sample(start, 900);
        traffic.sent(Kind::Shares, 100);
        traffic.sample(start + Duration::from_secs(5), 905);
        traffic.received(Kind::CatchUp, 40);
        traffic.sample(start + Duration::from_secs(900), 1_800);
        traffic.sent(Kind::Transfers, 7);
        traffic.sample(start + Duration::from_secs(905), 1_805);
        let slices: Vec<_> = traffic.slices().copied().collect();
        assert_eq!(slices.len(), 2);
        assert_eq!(slices[0].begins, 900);
        assert_eq!(slices[0].bytes.kinds[0], (0, 100));
        assert_eq!(slices[0].bytes.kinds[3], (40, 0));
        assert_eq!(slices[1].bytes.kinds[2], (0, 7));
        assert_eq!(traffic.since(1_800).kinds[0], (0, 0));
        assert_eq!(traffic.since(0).kinds[3], (40, 0));
    }

    #[test]
    fn only_two_days_are_kept() {
        let start = Instant::now();
        let mut traffic = Traffic::new(Meter::default(), start);
        for i in 0..(SLICES as u64 + 10) {
            traffic.sample(start, i * SLICE_SECONDS);
        }
        assert_eq!(traffic.slices().count(), SLICES);
        assert_eq!(traffic.slices().next().unwrap().begins, 10 * SLICE_SECONDS);
    }

    #[test]
    fn the_limit_spaces_answers_and_refuses_what_would_wait_too_long() {
        let now = Instant::now();
        let mut traffic = Traffic::new(Meter::default(), now);
        assert_eq!(traffic.when_to_answer(1_000_000, now), Some(now));
        traffic.set_limit(Some(100_000), now);
        assert_eq!(traffic.when_to_answer(500_000, now), Some(now));
        assert_eq!(
            traffic.when_to_answer(100, now),
            Some(now + Duration::from_secs(5))
        );
        // Ten more seconds of answers are queued; the next would wait past 15.
        assert!(traffic.when_to_answer(1_000_000, now).is_some());
        assert_eq!(traffic.when_to_answer(1, now), None);
        traffic.set_limit(Some(0), now);
        assert_eq!(traffic.limit(), None);
        assert_eq!(traffic.when_to_answer(1, now), Some(now));
    }
}
