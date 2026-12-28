//! The methods only the local address serves, for the program that runs the
//! node: its peers, bans and traffic, the upload limit, and what a picture of
//! the network over time needs. None changes what nodes say to each other.
//!
//! - `get_peers`: the connected peers.
//! - `get_bans`: the bans in force. `ban_peer <peer ID>` bans a connected
//!   peer and its address for a day, by hand. `lift_ban <target>` lifts a
//!   ban, named as `get_bans` names it. `disconnect_peer <peer ID>` closes a
//!   connection; the peer may come back.
//! - `get_traffic`: bytes each way now, since the node started, and by
//!   quarter hour for two days, on the wire and by kind.
//!   `set_upload_limit <bytes a second>` limits the answers to other
//!   nodes' requests, shared fairly between them; 0 lifts it. The node's
//!   own shares and blocks, and new ones it passes on by gossip, are never
//!   held back (Q158).
//! - `get_window_at <share height>`: the payout window, summed by miner, as
//!   it was when the share at that height on the best share chain was the
//!   newest.
//! - `get_block_list <from> <to>`: a light list of the best chain's blocks
//!   in a range of heights, at most [`MAX_BLOCK_LIST`].

use std::net::IpAddr;
use std::str::FromStr;

use jsonrpsee::types::ErrorObjectOwned;
use sc_crypto::encode_address;
use sc_net::peers::BanTarget;
use sc_net::traffic::{Bytes, SLICE_SECONDS};
use sc_net::{Multiaddr, Node, PeerId};
use sc_primitives::constants::PAYOUT_WINDOW_SHARES;
use sc_sharechain::weights::{WeightError, miner_weights};
use serde::Serialize;

use crate::rpc::{Tip, invalid, not_found};

/// The most blocks `get_block_list` returns at once.
pub const MAX_BLOCK_LIST: u64 = 1_000;

/// A connected peer.
#[derive(Clone, Debug, Serialize)]
pub struct PeerInfo {
    /// Its peer ID: what `ban_peer` and `disconnect_peer` take. A node takes
    /// a new one at each start.
    pub id: String,
    /// The IP address and port of the connection.
    pub address: String,
    /// Whether this node called it, or it called this node.
    pub outbound: bool,
    /// Whether it is one of this node's seeds.
    pub seed: bool,
    /// The program it says it is, once it has said.
    pub agent: Option<String>,
    /// The height of its best block, as it last said.
    pub block_height: Option<u64>,
    /// How long it took to answer, in milliseconds.
    pub answer_ms: Option<u64>,
    /// Bytes a second on the wire, received from it.
    pub received_per_second: u64,
    /// Bytes a second on the wire, sent to it.
    pub sent_per_second: u64,
    /// When it connected, in seconds since 1970.
    pub connected_since: u64,
    /// Its offences on this connection.
    pub offences: u32,
}

/// A ban in force.
#[derive(Clone, Debug, Serialize)]
pub struct BanInfo {
    /// What it covers: an IPv4 address, an IPv6 network as `<prefix>/64`,
    /// or a peer ID. `lift_ban` takes this text.
    pub target: String,
    /// `address`, `network` or `peer`.
    pub kind: &'static str,
    /// Whether the person running the node decided it.
    pub by_hand: bool,
    /// When it ends, in seconds since 1970.
    pub until: u64,
}

/// Bytes each way.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Both {
    /// Received.
    pub received: u64,
    /// Sent.
    pub sent: u64,
}

impl From<(u64, u64)> for Both {
    fn from((received, sent): (u64, u64)) -> Both {
        Both { received, sent }
    }
}

/// What passed over some time, on the wire and by kind.
#[derive(Clone, Copy, Debug, Default, Serialize, PartialEq, Eq)]
pub struct TrafficBytes {
    /// Everything on the wire, overhead included.
    pub wire: Both,
    /// New shares.
    pub shares: Both,
    /// New blocks.
    pub blocks: Both,
    /// Transfers waiting for a block.
    pub transfers: Both,
    /// Catching up: answers to nodes that catch up, and the answers this
    /// node gets while it does.
    pub catch_up: Both,
}

impl From<Bytes> for TrafficBytes {
    fn from(bytes: Bytes) -> TrafficBytes {
        let [shares, blocks, transfers, catch_up] = bytes.kinds;
        TrafficBytes {
            wire: bytes.wire.into(),
            shares: shares.into(),
            blocks: blocks.into(),
            transfers: transfers.into(),
            catch_up: catch_up.into(),
        }
    }
}

/// One quarter hour.
#[derive(Clone, Debug, Serialize)]
pub struct TrafficSlice {
    /// When it begins, in seconds since 1970.
    pub begins: u64,
    /// What passed in it.
    #[serde(flatten)]
    pub bytes: TrafficBytes,
}

/// The answer to `get_traffic`.
#[derive(Clone, Debug, Serialize)]
pub struct TrafficInfo {
    /// Bytes a second on the wire, over the last few seconds.
    pub per_second: Both,
    /// Everything since the node started.
    pub since_start: TrafficBytes,
    /// How long each slice covers, in seconds.
    pub slice_seconds: u64,
    /// The quarter hours of the last two days, oldest first. A program sums
    /// those from its own midnight.
    pub slices: Vec<TrafficSlice>,
    /// The upload limit for answers to other nodes' requests, in bytes a
    /// second, or `null` for none.
    pub upload_limit: Option<u64>,
}

/// One miner's part of a payout window.
#[derive(Clone, Debug, Serialize)]
pub struct WindowPart {
    /// The miner's address.
    pub address: String,
    /// Its weight, a decimal string.
    pub weight: String,
}

/// The answer to `get_window_at`.
#[derive(Clone, Debug, Serialize)]
pub struct WindowAt {
    /// The share the window ends at.
    pub ends_at: Tip,
    /// That share's time, in seconds since 1970.
    pub timestamp: u64,
    /// The sum of the weights, a decimal string. What is burned counts in
    /// it.
    pub total_weight: String,
    /// The weight whose part of a miner pool nobody receives, a decimal
    /// string.
    pub burned_weight: String,
    /// The miners, in address order.
    pub miners: Vec<WindowPart>,
}

/// One block of `get_block_list`.
#[derive(Clone, Debug, Serialize)]
pub struct BlockLine {
    /// Its height.
    pub height: u64,
    /// Its ID.
    pub id: String,
    /// Its time, in seconds since 1970.
    pub timestamp: u64,
    /// The height of its share on the share chain.
    pub share_height: u64,
    /// The miner who found it.
    pub finder: String,
    /// How many transfers it holds.
    pub transfers: usize,
}

/// The IP address and port of a multiaddress such as
/// `/ip4/192.0.2.1/tcp/7333`, as `192.0.2.1:7333` or `[2001:db8::1]:7333`.
fn ip_and_port(address: &Multiaddr) -> String {
    let text = address.to_string();
    let parts: Vec<&str> = text.split('/').collect();
    match parts.as_slice() {
        ["", "ip4", ip, "tcp", port, ..] => format!("{ip}:{port}"),
        ["", "ip6", ip, "tcp", port, ..] => format!("[{ip}]:{port}"),
        _ => text,
    }
}

/// `get_peers`.
pub fn peers(node: &Node) -> Vec<PeerInfo> {
    node.peer_views()
        .into_iter()
        .map(|peer| PeerInfo {
            id: peer.id.to_string(),
            address: ip_and_port(&peer.address),
            outbound: peer.outbound,
            seed: peer.seed,
            agent: peer.agent,
            block_height: peer.best_block_height,
            answer_ms: peer
                .answer_time
                .map(|time| u64::try_from(time.as_millis()).unwrap_or(u64::MAX)),
            received_per_second: peer.rate.0,
            sent_per_second: peer.rate.1,
            connected_since: peer.connected_at,
            offences: peer.offences,
        })
        .collect()
}

fn target_text(target: &BanTarget) -> (String, &'static str) {
    match target {
        BanTarget::Peer(bytes) => (
            PeerId::from_bytes(bytes).map_or_else(|_| hex::encode(bytes), |peer| peer.to_string()),
            "peer",
        ),
        BanTarget::Ipv4(octets) => (IpAddr::from(*octets).to_string(), "address"),
        BanTarget::Ipv6Prefix(prefix) => {
            let mut full = [0u8; 16];
            full[..8].copy_from_slice(prefix);
            (format!("{}/64", IpAddr::from(full)), "network")
        }
    }
}

/// A ban target from the text `get_bans` gives.
pub fn parse_target(text: &str) -> Result<BanTarget, ErrorObjectOwned> {
    let bad = || invalid("give a ban as get_bans names it");
    if let Some(prefix) = text.strip_suffix("/64") {
        let ip = IpAddr::from_str(prefix).map_err(|_| bad())?;
        return match BanTarget::address(ip) {
            Some(target @ BanTarget::Ipv6Prefix(_)) => Ok(target),
            _ => Err(bad()),
        };
    }
    if let Ok(ip) = IpAddr::from_str(text) {
        return BanTarget::address(ip).ok_or_else(bad);
    }
    PeerId::from_str(text)
        .map(|peer| BanTarget::peer(&peer))
        .map_err(|_| bad())
}

/// A peer ID given as a parameter.
pub fn parse_peer(text: &str) -> Result<PeerId, ErrorObjectOwned> {
    PeerId::from_str(text).map_err(|_| invalid("give a peer ID as get_peers names it"))
}

/// `get_bans`.
pub fn bans(node: &Node) -> Vec<BanInfo> {
    node.ban_views()
        .into_iter()
        .map(|ban| {
            let (target, kind) = target_text(&ban.target);
            BanInfo {
                target,
                kind,
                by_hand: ban.by_hand,
                until: ban.until,
            }
        })
        .collect()
}

/// `get_traffic`.
pub fn traffic(node: &Node) -> TrafficInfo {
    let traffic = node.traffic();
    TrafficInfo {
        per_second: traffic.rate().into(),
        since_start: traffic.totals().into(),
        slice_seconds: SLICE_SECONDS,
        slices: traffic
            .slices()
            .map(|slice| TrafficSlice {
                begins: slice.begins,
                bytes: slice.bytes.into(),
            })
            .collect(),
        upload_limit: traffic.limit(),
    }
}

/// `get_window_at`.
pub fn window_at(node: &Node, share_height: u64) -> Result<WindowAt, ErrorObjectOwned> {
    let chain = node.chain();
    let shares = chain.shares();
    let best = chain.best_share();
    if share_height > best.height() {
        return Err(not_found(format!("share height {share_height}")));
    }
    // A height with one share holds an ancestor of every share above it, so
    // the walk back can start at the lowest such height above the one asked.
    // Pruning removes only shares off the best chain, with their descendants.
    let start = (share_height..best.height())
        .take(PAYOUT_WINDOW_SHARES as usize)
        .find_map(|above| match shares.ids_at_height(above) {
            [only] => Some(*only),
            _ => None,
        })
        .unwrap_or(*best.id());
    let at = shares
        .ancestor_at_height(&start, share_height)
        .ok_or_else(|| not_found(format!("share height {share_height}")))?;
    let weights = miner_weights(shares, at.id(), PAYOUT_WINDOW_SHARES)
        .map_err(|error| ErrorObjectOwned::owned(-32603, error.to_string(), None::<()>))?;
    let total = weights.total().ok_or_else(|| {
        ErrorObjectOwned::owned(-32603, WeightError::WeightOverflows.to_string(), None::<()>)
    })?;
    Ok(WindowAt {
        ends_at: Tip {
            height: at.height(),
            id: at.id().to_string(),
        },
        timestamp: at.share().header.timestamp,
        total_weight: total.to_string(),
        burned_weight: weights.burned.to_string(),
        miners: weights
            .miners
            .into_iter()
            .map(|(address, weight)| WindowPart {
                address: encode_address(chain.network(), &address),
                weight: weight.to_string(),
            })
            .collect(),
    })
}

/// `get_block_list`.
pub fn block_list(node: &Node, from: u64, to: u64) -> Result<Vec<BlockLine>, ErrorObjectOwned> {
    if from > to {
        return Err(invalid("from is at most to"));
    }
    if to - from >= MAX_BLOCK_LIST {
        return Err(invalid(format!("at most {MAX_BLOCK_LIST} blocks at once")));
    }
    let chain = node.chain();
    let best = chain.best_block();
    let to = to.min(best.height());
    if from > to {
        return Ok(Vec::new());
    }
    let Some(top) = chain.blocks().ancestor_at_height(best.id(), to) else {
        return Ok(Vec::new());
    };
    let mut lines: Vec<BlockLine> = chain
        .blocks()
        .chain_from(top.id())
        .take_while(|block| block.height() >= from)
        .map(|stored| {
            let block = stored.block();
            BlockLine {
                height: stored.height(),
                id: stored.id().to_string(),
                timestamp: stored.timestamp(),
                share_height: block.share_header.share_height,
                finder: encode_address(chain.network(), &block.share_header.miner),
                transfers: block.transactions.len(),
            }
        })
        .collect();
    lines.reverse();
    Ok(lines)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_ban_target_reads_back_as_get_bans_writes_it() {
        let peer = PeerId::random();
        for target in [
            BanTarget::peer(&peer),
            BanTarget::address("192.0.2.9".parse().unwrap()).unwrap(),
            BanTarget::address("2001:db8:1:2:3:4:5:6".parse().unwrap()).unwrap(),
        ] {
            let (text, _) = target_text(&target);
            assert_eq!(parse_target(&text).unwrap(), target, "{text}");
        }
        let (text, kind) =
            target_text(&BanTarget::address("2001:db8:1:2::9".parse().unwrap()).unwrap());
        assert_eq!((text.as_str(), kind), ("2001:db8:1:2::/64", "network"));
        assert!(parse_target("127.0.0.1").is_err());
        assert!(parse_target("2001:db8::/48").is_err());
        assert!(parse_target("192.0.2.9/64").is_err());
        assert!(parse_target("nonsense").is_err());
    }

    #[test]
    fn an_address_is_written_as_ip_and_port() {
        let v4: Multiaddr = "/ip4/192.0.2.1/tcp/7333".parse().unwrap();
        let v6: Multiaddr = "/ip6/2001:db8::1/tcp/7333".parse().unwrap();
        assert_eq!(ip_and_port(&v4), "192.0.2.1:7333");
        assert_eq!(ip_and_port(&v6), "[2001:db8::1]:7333");
    }
}
