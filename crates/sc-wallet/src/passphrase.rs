//! Asking for a passphrase on the terminal.

use zeroize::Zeroizing;

/// The environment variable that gives the passphrase to scripts.
pub const PASSPHRASE_VARIABLE: &str = "SCARECROW_PASSPHRASE";

/// The passphrase of an existing file: from [`PASSPHRASE_VARIABLE`], or typed
/// on the terminal, which does not show it.
pub fn passphrase(prompt: &str) -> Result<Zeroizing<String>, String> {
    if let Some(value) = std::env::var_os(PASSPHRASE_VARIABLE) {
        return value
            .into_string()
            .map(Zeroizing::new)
            .map_err(|_| format!("{PASSPHRASE_VARIABLE} is not valid text"));
    }
    rpassword::prompt_password(prompt)
        .map(Zeroizing::new)
        .map_err(|error| format!("the passphrase could not be read: {error}"))
}

/// A passphrase for a new file, typed twice and not empty.
pub fn new_passphrase() -> Result<Zeroizing<String>, String> {
    let first = passphrase("New passphrase: ")?;
    if std::env::var_os(PASSPHRASE_VARIABLE).is_none() {
        let second = passphrase("Again: ")?;
        if *first != *second {
            return Err("the passphrases differ".to_string());
        }
    }
    if first.is_empty() {
        return Err("the passphrase is empty".to_string());
    }
    Ok(first)
}
