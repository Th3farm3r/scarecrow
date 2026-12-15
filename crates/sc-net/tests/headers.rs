//! Header sync: the locator, the headers a node serves, and the checks on
//! the headers it receives, before it fetches any body.

mod common;

use common::fake_pow::FakePow;
use common::{ALICE, Net};
use sc_net::headers::{
    HeaderError, check_headers, check_headers_before_pow, headers_after, locator,
};
use sc_primitives::Share;

/// A network of two nodes that never connect: node 0 mines `blocks`
/// blocks, and node 1 stays at the genesis block.
fn apart(blocks: u64) -> Net {
    let mut net = Net::start(1);
    net.add_node_with(common::local_config(Vec::new()));
    net.mine_blocks(0, *ALICE, blocks, &[0]);
    net
}

fn headers_of(net: &Net, index: usize, max: u16) -> Vec<Share> {
    net.call(index, move |node| {
        let chain = node.chain();
        let genesis = vec![*chain.blocks().genesis_id()];
        headers_after(chain, &genesis, max)
    })
}

fn check_on(net: &Net, index: usize, headers: Vec<Share>) -> Result<usize, HeaderError> {
    net.call(index, move |node| {
        check_headers(node.chain(), &headers, &mut FakePow::new()).map(|ids| ids.len())
    })
}

#[test]
fn the_locator_runs_from_the_best_block_to_the_genesis_block() {
    let net = apart(30);
    let (ids, best, genesis) = net.call(0, |node| {
        let chain = node.chain();
        (
            locator(chain),
            *chain.best_block().id(),
            *chain.blocks().genesis_id(),
        )
    });
    assert_eq!(ids.first(), Some(&best));
    assert_eq!(ids.last(), Some(&genesis));
    // Ten one apart, then doubling: far fewer than 31.
    assert!(ids.len() < 20, "{}", ids.len());
}

#[test]
fn headers_are_served_oldest_first_from_where_the_chains_meet() {
    let net = apart(12);
    let all = headers_of(&net, 0, 64);
    assert_eq!(all.len(), 12);
    assert_eq!(all[0].candidate.height, 1);
    assert_eq!(all[11].candidate.height, 12);
    assert_eq!(headers_of(&net, 0, 5).len(), 5);
}

#[test]
fn a_node_takes_valid_headers_and_wants_their_blocks() {
    let net = apart(8);
    let headers = headers_of(&net, 0, 64);
    assert_eq!(check_on(&net, 1, headers), Ok(8));
}

#[test]
fn a_header_with_the_wrong_block_difficulty_is_refused() {
    let net = apart(4);
    let mut headers = headers_of(&net, 0, 64);
    headers[2].candidate.block_difficulty += 1;
    // Its commitment must still match, so the only fault is the difficulty.
    headers[2].header.block_commitment = sc_crypto::block_candidate_id(&headers[2].candidate);
    assert!(matches!(
        check_on(&net, 1, headers),
        Err(HeaderError::WrongDifficulty(_))
    ));
}

#[test]
fn a_header_whose_proof_of_work_misses_the_block_difficulty_is_refused() {
    let net = apart(4);
    let mut headers = headers_of(&net, 0, 64);
    headers[3].header.nonce = 1;
    assert!(matches!(
        check_on(&net, 1, headers),
        Err(HeaderError::ProofOfWorkTooWeak(_))
    ));
}

#[test]
fn headers_that_do_not_link_are_refused() {
    let net = apart(4);
    let mut headers = headers_of(&net, 0, 64);
    headers.remove(1);
    assert!(matches!(
        check_on(&net, 1, headers),
        Err(HeaderError::NotLinked(_))
    ));
}

#[test]
fn a_header_whose_candidate_does_not_match_its_commitment_is_refused() {
    let net = apart(4);
    let mut headers = headers_of(&net, 0, 64);
    headers[0].candidate.state_root = sc_primitives::Hash256([7; 32]);
    assert!(matches!(
        check_on(&net, 1, headers),
        Err(HeaderError::CommitmentDoesNotMatch(_))
    ));
}

#[test]
fn the_checks_before_the_proof_of_work_compute_no_hash_and_give_one_job_a_header() {
    let net = apart(4);
    let headers = headers_of(&net, 0, 64);
    let count = headers.len();
    let jobs = net.call(1, move |node| {
        check_headers_before_pow(node.chain(), &headers)
            .unwrap()
            .into_iter()
            .map(|job| job.id)
            .collect::<Vec<_>>()
    });
    assert_eq!(jobs.len(), count);
    // A header too weak for its block passes these checks: only its hash
    // tells.
    let mut weak = headers_of(&net, 0, 64);
    weak[3].header.nonce = 1;
    assert!(net.call(1, move |node| {
        check_headers_before_pow(node.chain(), &weak).is_ok()
    }));
}
