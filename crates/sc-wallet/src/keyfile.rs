//! The key file: the wallet's entropy and how many addresses it uses,
//! encrypted under a passphrase.
//!
//! The passphrase gives a 32-byte key through Argon2id, with a random salt.
//! The contents are sealed with XChaCha20-Poly1305 under a random nonce. The
//! file's header, which holds the Argon2 settings, the salt and the nonce,
//! is authenticated as associated data, so none of it can be changed
//! unnoticed. A wrong passphrase and a damaged file both fail to open.
//!
//! The recovery phrase itself is never written: the file holds the entropy
//! it encodes, and only in encrypted form.

use std::fmt;
use std::io::Write;
use std::path::Path;

use argon2::{Algorithm, Argon2, Params, Version};
use borsh::{BorshDeserialize, BorshSerialize};
use chacha20poly1305::aead::{Aead, KeyInit, Payload};
use chacha20poly1305::{XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, Zeroizing};

use crate::phrase::{ENTROPY_LEN, Entropy};

/// The first bytes of every key file.
pub const MAGIC: [u8; 8] = *b"SCWALLET";

/// The format this code writes.
pub const FORMAT: u8 = 1;

/// Argon2id's memory, in KiB: 64 MiB.
pub const ARGON2_MEMORY_KIB: u32 = 64 * 1024;
/// Argon2id's passes over the memory.
pub const ARGON2_PASSES: u32 = 3;
/// Argon2id's lanes.
pub const ARGON2_LANES: u32 = 1;

/// The most memory a key file may ask Argon2id for: 1 GiB. The settings are
/// read from the file before it is authenticated, so a damaged or hostile
/// file must not be able to make the wallet allocate without limit.
pub const MAX_ARGON2_MEMORY_KIB: u32 = 1024 * 1024;
/// The most passes a key file may ask for.
pub const MAX_ARGON2_PASSES: u32 = 16;
/// The most lanes a key file may ask for.
pub const MAX_ARGON2_LANES: u32 = 16;

/// Why a key file could not be read or written.
#[derive(Debug)]
pub enum KeyFileError {
    /// The file could not be read or written.
    Io(std::io::Error),
    /// The file is not a Scarecrow key file, or not one this version reads.
    NotAKeyFile,
    /// The passphrase is wrong, or the file is damaged.
    WrongPassphrase,
    /// The Argon2 settings in the file are not valid.
    BadSettings,
    /// The operating system gave no randomness.
    NoRandomness,
    /// A file is already there, and a new wallet does not replace one.
    AlreadyExists,
}

impl fmt::Display for KeyFileError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            KeyFileError::Io(error) => write!(f, "{error}"),
            KeyFileError::NotAKeyFile => write!(f, "this is not a Scarecrow key file"),
            KeyFileError::WrongPassphrase => {
                write!(f, "the passphrase is wrong, or the key file is damaged")
            }
            KeyFileError::BadSettings => write!(f, "the key file's settings are not valid"),
            KeyFileError::NoRandomness => write!(f, "the system gave no random numbers"),
            KeyFileError::AlreadyExists => {
                write!(f, "a key file is already there; it is not replaced")
            }
        }
    }
}

impl std::error::Error for KeyFileError {}

impl From<std::io::Error> for KeyFileError {
    fn from(error: std::io::Error) -> KeyFileError {
        KeyFileError::Io(error)
    }
}

/// What the file holds once opened.
#[derive(Clone, Debug)]
pub struct WalletContents {
    /// The entropy the recovery phrase encodes.
    pub entropy: Entropy,
    /// How many addresses the wallet uses: numbers 0 to `addresses - 1`.
    pub addresses: u32,
}

/// The header, authenticated but not secret.
#[derive(Clone, Debug, PartialEq, Eq, BorshSerialize, BorshDeserialize)]
struct Header {
    magic: [u8; 8],
    format: u8,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
    salt: [u8; 16],
    nonce: [u8; 24],
}

/// The whole file.
#[derive(Clone, Debug, BorshSerialize, BorshDeserialize)]
struct File {
    header: Header,
    ciphertext: Vec<u8>,
}

/// The sealed contents.
#[derive(BorshSerialize, BorshDeserialize)]
struct Plain {
    entropy: [u8; ENTROPY_LEN],
    addresses: u32,
}

impl Drop for Plain {
    fn drop(&mut self) {
        self.entropy.zeroize();
    }
}

fn random<const N: usize>() -> Result<[u8; N], KeyFileError> {
    let mut bytes = [0u8; N];
    getrandom::fill(&mut bytes).map_err(|_| KeyFileError::NoRandomness)?;
    Ok(bytes)
}

fn cipher(passphrase: &str, header: &Header) -> Result<XChaCha20Poly1305, KeyFileError> {
    if header.memory_kib > MAX_ARGON2_MEMORY_KIB
        || header.passes > MAX_ARGON2_PASSES
        || header.lanes > MAX_ARGON2_LANES
    {
        return Err(KeyFileError::BadSettings);
    }
    let params = Params::new(header.memory_kib, header.passes, header.lanes, Some(32))
        .map_err(|_| KeyFileError::BadSettings)?;
    let argon2 = Argon2::new(Algorithm::Argon2id, Version::V0x13, params);
    let mut key = Zeroizing::new([0u8; 32]);
    argon2
        .hash_password_into(passphrase.as_bytes(), &header.salt, key.as_mut())
        .map_err(|_| KeyFileError::BadSettings)?;
    XChaCha20Poly1305::new_from_slice(key.as_ref()).map_err(|_| KeyFileError::BadSettings)
}

/// Encrypts the contents under the passphrase, with the default settings.
pub fn seal(contents: &WalletContents, passphrase: &str) -> Result<Vec<u8>, KeyFileError> {
    seal_with(
        contents,
        passphrase,
        ARGON2_MEMORY_KIB,
        ARGON2_PASSES,
        ARGON2_LANES,
    )
}

/// Encrypts the contents under the passphrase, with these Argon2 settings.
/// Tests use small ones.
pub fn seal_with(
    contents: &WalletContents,
    passphrase: &str,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
) -> Result<Vec<u8>, KeyFileError> {
    let plain = Plain {
        entropy: *contents.entropy.as_bytes(),
        addresses: contents.addresses,
    };
    let message = Zeroizing::new(borsh::to_vec(&plain).expect("encoding to memory succeeds"));
    seal_secret(MAGIC, &message, passphrase, memory_kib, passes, lanes)
}

/// Encrypts any secret under the passphrase, in a file that starts with
/// `magic`. The release key's file is made this way too.
pub fn seal_secret(
    magic: [u8; 8],
    secret: &[u8],
    passphrase: &str,
    memory_kib: u32,
    passes: u32,
    lanes: u32,
) -> Result<Vec<u8>, KeyFileError> {
    let header = Header {
        magic,
        format: FORMAT,
        memory_kib,
        passes,
        lanes,
        salt: random()?,
        nonce: random()?,
    };
    let aad = borsh::to_vec(&header).expect("encoding to memory succeeds");
    let ciphertext = cipher(passphrase, &header)?
        .encrypt(
            &XNonce::from(header.nonce),
            Payload {
                msg: secret,
                aad: &aad,
            },
        )
        .expect("encrypting to memory succeeds");
    Ok(borsh::to_vec(&File { header, ciphertext }).expect("encoding to memory succeeds"))
}

/// Decrypts a file made by [`seal_secret`] with the same `magic`.
pub fn open_secret(
    magic: [u8; 8],
    bytes: &[u8],
    passphrase: &str,
) -> Result<Zeroizing<Vec<u8>>, KeyFileError> {
    let file: File = borsh::from_slice(bytes).map_err(|_| KeyFileError::NotAKeyFile)?;
    if file.header.magic != magic || file.header.format != FORMAT {
        return Err(KeyFileError::NotAKeyFile);
    }
    let aad = borsh::to_vec(&file.header).expect("encoding to memory succeeds");
    cipher(passphrase, &file.header)?
        .decrypt(
            &XNonce::from(file.header.nonce),
            Payload {
                msg: &file.ciphertext,
                aad: &aad,
            },
        )
        .map(Zeroizing::new)
        .map_err(|_| KeyFileError::WrongPassphrase)
}

/// Decrypts a key file.
pub fn open(bytes: &[u8], passphrase: &str) -> Result<WalletContents, KeyFileError> {
    let message = open_secret(MAGIC, bytes, passphrase)?;
    let plain: Plain = borsh::from_slice(&message).map_err(|_| KeyFileError::WrongPassphrase)?;
    Ok(WalletContents {
        entropy: Entropy::from_bytes(plain.entropy),
        addresses: plain.addresses,
    })
}

/// Reads and decrypts the key file at `path`.
pub fn load(path: &Path, passphrase: &str) -> Result<WalletContents, KeyFileError> {
    open(&std::fs::read(path)?, passphrase)
}

/// Writes a key file. A new wallet (`replace` false) never overwrites a
/// file. The bytes go to a temporary file first, which then takes the name,
/// so a crash leaves the old file or the new one, never half of one.
pub fn save(path: &Path, bytes: &[u8], replace: bool) -> Result<(), KeyFileError> {
    if !replace && path.exists() {
        return Err(KeyFileError::AlreadyExists);
    }
    if let Some(parent) = path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary = path.as_os_str().to_owned();
    temporary.push(".new");
    let temporary = std::path::PathBuf::from(temporary);
    {
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        restrict_to_owner(&mut options);
        let mut file = options.open(&temporary)?;
        file.write_all(bytes)?;
        file.sync_all()?;
    }
    std::fs::rename(&temporary, path)?;
    Ok(())
}

/// On Unix, a new key file is readable by its owner only. Windows gives a
/// file in the user's profile the owner's permissions already.
#[cfg(unix)]
fn restrict_to_owner(options: &mut std::fs::OpenOptions) {
    use std::os::unix::fs::OpenOptionsExt;
    options.mode(0o600);
}

#[cfg(not(unix))]
fn restrict_to_owner(_options: &mut std::fs::OpenOptions) {}
