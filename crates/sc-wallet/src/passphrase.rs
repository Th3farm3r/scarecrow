//! Asking for a passphrase on the terminal.

use zeroize::Zeroizing;

/// The environment variable that gives the passphrase to scripts.
pub const PASSPHRASE_VARIABLE: &str = "SCARECROW_PASSPHRASE";

/// The fewest characters of a new passphrase (DECISIONS.md, Q161). A file
/// with a shorter one, from before, still opens with it.
pub const MIN_PASSPHRASE_CHARS: usize = 8;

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

/// A passphrase for a new file, typed twice, of at least
/// [`MIN_PASSPHRASE_CHARS`] characters.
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
    long_enough(&first)?;
    Ok(first)
}

/// Whether a new passphrase has [`MIN_PASSPHRASE_CHARS`] characters or more,
/// counted as characters, not bytes, with the reason if not.
pub fn long_enough(passphrase: &str) -> Result<(), String> {
    if passphrase.chars().count() < MIN_PASSPHRASE_CHARS {
        return Err(format!(
            "the passphrase needs at least {MIN_PASSPHRASE_CHARS} characters: anyone with a copy \
             of the file can try short ones until one fits"
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_characters_are_enough_and_seven_are_not() {
        assert!(long_enough("12345678").is_ok());
        assert!(
            long_enough("1234567")
                .unwrap_err()
                .contains("at least 8 characters")
        );
        // Characters, not bytes: seven letters of two bytes each are too few.
        assert!(long_enough("ééééééé").is_err());
        assert!(long_enough("éééééééé").is_ok());
    }
}
