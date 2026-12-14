//! `scarecrowd`: the Scarecrow node, with its built-in miner and RPC.
//!
//! The miner is in the library of this crate. The program itself is filled
//! in when storage and networking exist, in milestones 5 and 6.

#![forbid(unsafe_code)]

fn main() {
    println!("scarecrowd {} (scaffold only)", env!("CARGO_PKG_VERSION"));
}
