//! The recovery phrase.
//!
//! A wallet starts from 32 bytes of random entropy, shown to the person once
//! as 24 words in the BIP39 English encoding. Only BIP39's word encoding and
//! its checksum are used. Its seed derivation, PBKDF2 over the words, is not:
//! keys come from the entropy itself ([`crate::keys`]).

use std::fmt;

use bip39::{Language, Mnemonic};
use zeroize::Zeroizing;

/// The length of the entropy, in bytes.
pub const ENTROPY_LEN: usize = 32;

/// The number of words in a phrase.
pub const PHRASE_WORDS: usize = 24;

/// A wallet's entropy. It is wiped from memory when dropped.
#[derive(Clone)]
pub struct Entropy(Zeroizing<[u8; ENTROPY_LEN]>);

impl Entropy {
    /// Entropy with these bytes.
    pub fn from_bytes(bytes: [u8; ENTROPY_LEN]) -> Entropy {
        Entropy(Zeroizing::new(bytes))
    }

    /// New entropy from the operating system's random source.
    pub fn generate() -> Result<Entropy, PhraseError> {
        let mut bytes = Zeroizing::new([0u8; ENTROPY_LEN]);
        getrandom::fill(bytes.as_mut()).map_err(|_| PhraseError::NoRandomness)?;
        Ok(Entropy(bytes))
    }

    /// The bytes.
    pub fn as_bytes(&self) -> &[u8; ENTROPY_LEN] {
        &self.0
    }
}

impl fmt::Debug for Entropy {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // Never printed: it is the wallet.
        write!(f, "Entropy(..)")
    }
}

/// Why a phrase was refused.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PhraseError {
    /// The phrase does not have 24 words.
    WrongLength(usize),
    /// A word is not in the BIP39 English list.
    UnknownWord(String),
    /// The words do not end with the right checksum: one is mistyped or
    /// out of order.
    BadChecksum,
    /// The operating system gave no randomness.
    NoRandomness,
}

impl fmt::Display for PhraseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PhraseError::WrongLength(count) => {
                write!(f, "a recovery phrase has {PHRASE_WORDS} words, not {count}")
            }
            PhraseError::UnknownWord(word) => write!(f, "\"{word}\" is not a recovery word"),
            PhraseError::BadChecksum => write!(
                f,
                "the phrase's checksum does not match: a word is mistyped or out of order"
            ),
            PhraseError::NoRandomness => write!(f, "the system gave no random numbers"),
        }
    }
}

impl std::error::Error for PhraseError {}

/// The 24-word phrase for the entropy.
pub fn to_phrase(entropy: &Entropy) -> Zeroizing<String> {
    let mnemonic = Mnemonic::from_entropy_in(Language::English, entropy.as_bytes())
        .expect("32 bytes is a valid BIP39 entropy length");
    Zeroizing::new(mnemonic.to_string())
}

/// The entropy a phrase encodes. Case and the spaces between words do not
/// matter.
pub fn from_phrase(phrase: &str) -> Result<Entropy, PhraseError> {
    let words: Vec<String> = phrase.split_whitespace().map(str::to_lowercase).collect();
    if words.len() != PHRASE_WORDS {
        return Err(PhraseError::WrongLength(words.len()));
    }
    let list = Language::English.word_list();
    if let Some(word) = words.iter().find(|word| !list.contains(&word.as_str())) {
        return Err(PhraseError::UnknownWord(word.clone()));
    }
    let normalized = Zeroizing::new(words.join(" "));
    let mnemonic = Mnemonic::parse_in_normalized(Language::English, &normalized)
        .map_err(|_| PhraseError::BadChecksum)?;
    let (bytes, length) = mnemonic.to_entropy_array();
    if length != ENTROPY_LEN {
        return Err(PhraseError::WrongLength(words.len()));
    }
    let mut entropy = [0u8; ENTROPY_LEN];
    entropy.copy_from_slice(&bytes[..ENTROPY_LEN]);
    Ok(Entropy::from_bytes(entropy))
}
