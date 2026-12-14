//! Address derivation and the Bech32m text form.

use std::fmt;

use bech32::primitives::decode::CheckedHrpstring;
use bech32::{Bech32m, Hrp};
use sc_primitives::constants::{ADDRESS_LEN, SCHEME_ID_TREASURY, TREASURY_ADDRESS_TEXT};
use sc_primitives::{Address, Network};

use crate::hash::{sha3_256, sha3_256_of_parts};

/// The address of a public key: the scheme ID, then SHA3-256 of the scheme ID
/// followed by the public key.
pub fn address_from_public_key(scheme_id: u8, public_key: &[u8]) -> Address {
    Address {
        scheme_id,
        key_hash: sha3_256_of_parts(&[&[scheme_id], public_key]).0,
    }
}

/// The treasury address: scheme ID 0x00, then SHA3-256 of the text
/// `scarecrow/treasury`. No key hashes to it, so nothing can spend from it.
pub fn treasury_address() -> Address {
    Address {
        scheme_id: SCHEME_ID_TREASURY,
        key_hash: sha3_256(TREASURY_ADDRESS_TEXT).0,
    }
}

/// Why a text is not an address of the expected network.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AddressError {
    /// The text is not valid Bech32m.
    NotBech32m,
    /// The prefix belongs to another network or to something else.
    WrongPrefix,
    /// The data is not 33 bytes.
    WrongLength(usize),
    /// The text decodes, but it is not the one canonical spelling of its
    /// address, for example because it is in upper case.
    NotCanonical,
}

impl fmt::Display for AddressError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            AddressError::NotBech32m => write!(f, "address is not valid Bech32m"),
            AddressError::WrongPrefix => write!(f, "address prefix is for another network"),
            AddressError::WrongLength(length) => {
                write!(f, "address holds {length} bytes, expected {ADDRESS_LEN}")
            }
            AddressError::NotCanonical => write!(f, "address is not in its canonical spelling"),
        }
    }
}

impl std::error::Error for AddressError {}

/// The Bech32m text of an address on the given network.
pub fn encode_address(network: Network, address: &Address) -> String {
    let prefix = Hrp::parse(network.address_prefix())
        .expect("the network prefixes are valid Bech32 prefixes");
    bech32::encode::<Bech32m>(prefix, &address.to_bytes())
        .expect("a 33-byte address is within the Bech32m length limit")
}

/// Reads the Bech32m text of an address on the given network.
///
/// Only the exact text that [`encode_address`] produces is accepted, so each
/// address has one spelling.
pub fn decode_address(network: Network, text: &str) -> Result<Address, AddressError> {
    let checked = CheckedHrpstring::new::<Bech32m>(text).map_err(|_| AddressError::NotBech32m)?;
    if checked.hrp().as_str() != network.address_prefix() {
        // An upper-case spelling of the right prefix is a spelling problem,
        // not another network.
        if checked.hrp().to_lowercase() == network.address_prefix() {
            return Err(AddressError::NotCanonical);
        }
        return Err(AddressError::WrongPrefix);
    }
    let bytes: Vec<u8> = checked.byte_iter().collect();
    let bytes: [u8; ADDRESS_LEN] = bytes
        .try_into()
        .map_err(|bytes: Vec<u8>| AddressError::WrongLength(bytes.len()))?;
    let address = Address::from_bytes(bytes);
    if encode_address(network, &address) != text {
        return Err(AddressError::NotCanonical);
    }
    Ok(address)
}
