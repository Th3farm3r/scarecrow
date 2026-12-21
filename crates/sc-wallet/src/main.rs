//! `scarecrow-cli`: the Scarecrow command-line wallet.
//!
//! ```text
//! scarecrow-cli [--wallet <path>] [--rpc <url>] [--data-dir <path>] <command>
//!
//!   new-wallet               create a wallet and show its recovery phrase once
//!   restore                  rebuild a wallet from its recovery phrase
//!   new-address              derive the wallet's next address
//!   balance                  spendable and locked amounts, with unlock heights
//!   send <address> <amount>  send straw, such as 1.5, to an address
//!   history [--from <h>]     the wallet's transfers and mining payouts
//! ```
//!
//! The wallet file defaults to `.scarecrow/testnet-wallet.dat` in the home
//! directory, apart from the node's data so that resetting the node keeps
//! it. The node's RPC defaults to `http://127.0.0.1:28281`. The wallet reads
//! the token the RPC asks for from the node's data directory, which defaults
//! to `.scarecrow/testnet` in the home directory, as the node's own does.
//!
//! The passphrase is asked for on the terminal. For scripts, the
//! `SCARECROW_PASSPHRASE` environment variable gives it instead.

#![forbid(unsafe_code)]

use std::collections::BTreeSet;
use std::io::{BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

use sc_crypto::{decode_address, encode_address};
use sc_primitives::Network;
use sc_wallet::client::{Client, ClientError, DEFAULT_RPC_URL};
use sc_wallet::keyfile::{self, WalletContents};
use sc_wallet::keys::wallet_key;
use sc_wallet::passphrase::{new_passphrase, passphrase};
use sc_wallet::phrase::{Entropy, from_phrase, to_phrase};
use sc_wallet::transfer::{can_receive, format_straw, minimum_fee, parse_straw, signed_transfer};
use zeroize::Zeroizing;

const NETWORK: Network = Network::Testnet;

const USAGE: &str = "usage: scarecrow-cli [--wallet <path>] [--rpc <url>] [--data-dir <path>] \
                     <command>

commands:
  new-wallet               create a wallet and show its recovery phrase once
  restore [--addresses <n>]
                           rebuild a wallet from its recovery phrase
  new-address              derive the wallet's next address
  balance                  spendable and locked amounts, with unlock heights
  send <address> <amount>  send straw, such as 1.5, to an address
  history [--from <height>]
                           the wallet's transfers and mining payouts";

struct Options {
    wallet: PathBuf,
    rpc: String,
    /// The node's data directory.
    data_dir: PathBuf,
    command: Vec<String>,
}

fn in_scarecrow_dir(name: &str) -> Option<PathBuf> {
    Some(std::env::home_dir()?.join(".scarecrow").join(name))
}

/// Why the program ends before it begins.
#[derive(Debug)]
enum Stop {
    /// What was asked for: the version, or the help.
    Answer(String),
    /// The options are wrong.
    Mistake(String),
}

impl<T: Into<String>> From<T> for Stop {
    fn from(message: T) -> Stop {
        Stop::Mistake(message.into())
    }
}

fn parse(args: impl IntoIterator<Item = String>) -> Result<Options, Stop> {
    let mut wallet = None;
    let mut data_dir = None;
    let mut rpc = DEFAULT_RPC_URL.to_string();
    let mut args = args.into_iter();
    let mut command = Vec::new();
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--wallet" => wallet = Some(PathBuf::from(args.next().ok_or("--wallet needs a path")?)),
            "--rpc" => rpc = args.next().ok_or("--rpc needs a URL")?,
            "--data-dir" => {
                data_dir = Some(PathBuf::from(args.next().ok_or("--data-dir needs a path")?));
            }
            "--help" | "-h" => return Err(Stop::Answer(USAGE.to_string())),
            "--version" => {
                return Err(Stop::Answer(format!(
                    "scarecrow-cli {}",
                    env!("CARGO_PKG_VERSION")
                )));
            }
            _ => {
                command.push(arg);
                command.extend(args.by_ref());
            }
        }
    }
    if command.is_empty() {
        return Err(USAGE.into());
    }
    let wallet = wallet
        .or_else(|| in_scarecrow_dir("testnet-wallet.dat"))
        .ok_or("no home directory: give --wallet")?;
    let data_dir = data_dir
        .or_else(|| in_scarecrow_dir("testnet"))
        .ok_or("no home directory: give --data-dir")?;
    Ok(Options {
        wallet,
        rpc,
        data_dir,
        command,
    })
}

fn open(options: &Options) -> Result<(WalletContents, Zeroizing<String>), String> {
    let passphrase = passphrase("Passphrase: ")?;
    let contents =
        keyfile::load(&options.wallet, &passphrase).map_err(|error| error.to_string())?;
    Ok((contents, passphrase))
}

fn store(
    options: &Options,
    contents: &WalletContents,
    passphrase: &str,
    replace: bool,
) -> Result<(), String> {
    let bytes = keyfile::seal(contents, passphrase).map_err(|error| error.to_string())?;
    keyfile::save(&options.wallet, &bytes, replace).map_err(|error| error.to_string())
}

fn connect(options: &Options) -> Result<Client, String> {
    Client::new(&options.rpc, &options.data_dir).map_err(|error| error.to_string())
}

fn address_text(entropy: &Entropy, index: u32) -> String {
    encode_address(NETWORK, &wallet_key(entropy, index).address)
}

fn new_wallet(options: &Options) -> Result<(), String> {
    if options.wallet.exists() {
        return Err(format!(
            "a wallet is already at {}; it is not replaced",
            options.wallet.display()
        ));
    }
    let entropy = Entropy::generate().map_err(|error| error.to_string())?;
    let passphrase = new_passphrase()?;
    let contents = WalletContents {
        entropy,
        addresses: 1,
    };
    store(options, &contents, &passphrase, false)?;
    let phrase = Zeroizing::new(to_phrase(&contents.entropy));
    let stdin = std::io::stdin();
    // Only a person at a terminal can press Enter.
    let mut person = stdin.is_terminal().then(|| stdin.lock());
    show_phrase(
        &mut std::io::stdout(),
        &phrase,
        person.as_mut().map(|lock| lock as &mut dyn BufRead),
    )
    .map_err(|error| format!("the phrase could not be shown: {error}"))?;
    remind(&mut std::io::stdout(), options, &contents).map_err(|error| error.to_string())
}

/// Shows the 24 words. With `person`, a terminal's input, it waits until
/// Enter is pressed, so that the words are written down before anything else
/// appears.
fn show_phrase(
    out: &mut dyn Write,
    phrase: &str,
    person: Option<&mut dyn BufRead>,
) -> std::io::Result<()> {
    writeln!(
        out,
        "Your recovery phrase. Anyone who has it can spend from this wallet."
    )?;
    writeln!(out)?;
    for (number, word) in phrase.split(' ').enumerate() {
        writeln!(out, "  {:>2}. {word}", number + 1)?;
    }
    writeln!(out)?;
    match person {
        Some(person) => {
            write!(
                out,
                "Write these 24 words down now. They are shown only once. \
                 Press Enter when you have them."
            )?;
            out.flush()?;
            let mut line = String::new();
            person.read_line(&mut line)?;
        }
        None => writeln!(
            out,
            "Write these 24 words down now. They are shown only once."
        )?,
    }
    writeln!(out)
}

/// What the person must know about a wallet just made or restored: its
/// addresses, where its file is, and what the words are for.
fn remind(
    out: &mut dyn Write,
    options: &Options,
    contents: &WalletContents,
) -> std::io::Result<()> {
    for index in 0..contents.addresses {
        writeln!(
            out,
            "Address {index}: {}",
            address_text(&contents.entropy, index)
        )?;
    }
    writeln!(out, "The wallet file: {}", options.wallet.display())?;
    writeln!(out, "Without the 24 words, nobody can restore this wallet.")
}

/// The 24 words: typed on a terminal, which does not show them, as it does
/// not show a passphrase; or a line from a script (DECISIONS.md, Q160).
fn recovery_phrase() -> Result<Zeroizing<String>, String> {
    let unreadable = |error: std::io::Error| format!("the phrase could not be read: {error}");
    if std::io::stdin().is_terminal() {
        return rpassword::prompt_password("Recovery phrase: ")
            .map(Zeroizing::new)
            .map_err(unreadable);
    }
    eprint!("Recovery phrase: ");
    let _ = std::io::stderr().flush();
    let mut line = Zeroizing::new(String::new());
    std::io::stdin()
        .lock()
        .read_line(&mut line)
        .map_err(unreadable)?;
    Ok(line)
}

fn restore(options: &Options, args: &[String]) -> Result<(), String> {
    let addresses = match args {
        [] => 1,
        [flag, count] if flag == "--addresses" => count
            .parse::<u32>()
            .ok()
            .filter(|count| *count > 0)
            .ok_or(format!("--addresses: {count} is not a number of addresses"))?,
        _ => return Err(USAGE.to_string()),
    };
    if options.wallet.exists() {
        return Err(format!(
            "a wallet is already at {}; it is not replaced",
            options.wallet.display()
        ));
    }
    let line = recovery_phrase()?;
    let entropy = from_phrase(&line).map_err(|error| error.to_string())?;
    let passphrase = new_passphrase()?;
    let contents = WalletContents { entropy, addresses };
    store(options, &contents, &passphrase, false)?;
    remind(&mut std::io::stdout(), options, &contents).map_err(|error| error.to_string())
}

fn new_address(options: &Options) -> Result<(), String> {
    let (mut contents, passphrase) = open(options)?;
    let index = contents.addresses;
    contents.addresses = index
        .checked_add(1)
        .ok_or("the wallet has every address it can have")?;
    store(options, &contents, &passphrase, true)?;
    println!(
        "Address {index}: {}",
        address_text(&contents.entropy, index)
    );
    Ok(())
}

/// The first block that can hold a transfer of coins that unlock at `height`.
///
/// The rules would let them be spent in the block that unlocks them. The pool
/// checks a transfer against the state after the best block, so it takes one
/// only once that block is there. The wallet counts coins as spendable from
/// the same moment, and so never offers what the pool refuses.
fn spendable_from(height: u64) -> u64 {
    height.saturating_add(1)
}

fn balance(options: &Options) -> Result<(), String> {
    let (contents, _) = open(options)?;
    let client = connect(options)?;
    let info = client.info().map_err(|error| error.to_string())?;
    let mut spendable = 0u128;
    let mut locked = 0u128;
    for index in 0..contents.addresses {
        let address = address_text(&contents.entropy, index);
        let account = client
            .account(&address)
            .map_err(|error| error.to_string())?;
        let account_locked: u64 = account.locked.iter().map(|bucket| bucket.amount).sum();
        println!(
            "{index:>3}  {address}  {} straw spendable, {} locked",
            format_straw(account.balance),
            format_straw(account_locked)
        );
        for bucket in &account.locked {
            println!(
                "       {} straw unlocks at height {}, spendable from {}",
                format_straw(bucket.amount),
                bucket.unlocks_at_height,
                spendable_from(bucket.unlocks_at_height)
            );
        }
        spendable += u128::from(account.balance);
        locked += u128::from(account_locked);
    }
    let total = |wisps: u128| format_straw(u64::try_from(wisps).unwrap_or(u64::MAX));
    println!(
        "Total: {} straw spendable, {} locked, at height {}{}",
        total(spendable),
        total(locked),
        info.best_block.height,
        if info.syncing {
            " (the node is still syncing)"
        } else {
            ""
        }
    );
    Ok(())
}

fn send(options: &Options, args: &[String]) -> Result<(), String> {
    let [recipient, amount] = args else {
        return Err("usage: scarecrow-cli send <address> <amount>".to_string());
    };
    let recipient = decode_address(NETWORK, recipient)
        .map_err(|error| format!("{recipient} is not an address: {error}"))?;
    if !can_receive(&recipient) {
        return Err("that address has a signature scheme this network does not use".to_string());
    }
    let amount = parse_straw(amount).map_err(|error| error.to_string())?;
    let (contents, _) = open(options)?;
    let client = connect(options)?;

    // The first address that can pay the amount and its fee alone. Transfers
    // still in the pool are not in the balance. If they leave too little, the
    // node refuses this one, and the next address is tried.
    let mut refused = None;
    for index in 0..contents.addresses {
        let key = wallet_key(&contents.entropy, index);
        let text = encode_address(NETWORK, &key.address);
        let account = client.account(&text).map_err(|error| error.to_string())?;
        let carries_key = account.next_carries_key();
        let fee = minimum_fee(carries_key);
        if u128::from(account.balance) < u128::from(amount) + u128::from(fee) {
            continue;
        }
        let transaction =
            signed_transfer(&key, account.next_nonce, !carries_key, recipient, amount);
        let id = match client.submit(&transaction) {
            Ok(id) => id,
            Err(error @ ClientError::Refused { .. }) => {
                refused = Some(format!("the node refused the transfer: {error}"));
                continue;
            }
            Err(error) => return Err(error.to_string()),
        };
        println!(
            "Sent {} straw from address {index}, fee {} straw. Transaction {id}",
            format_straw(amount),
            format_straw(fee)
        );
        return Ok(());
    }
    Err(refused.unwrap_or_else(|| {
        format!(
            "no address of this wallet holds {} straw plus the fee",
            format_straw(amount)
        )
    }))
}

fn history(options: &Options, args: &[String]) -> Result<(), String> {
    let from = match args {
        [] => 0,
        [flag, height] if flag == "--from" => height
            .parse::<u64>()
            .map_err(|_| format!("--from: {height} is not a height"))?,
        _ => return Err(USAGE.to_string()),
    };
    let (contents, _) = open(options)?;
    let ours: BTreeSet<String> = (0..contents.addresses)
        .map(|index| address_text(&contents.entropy, index))
        .collect();
    let client = connect(options)?;
    let tip = client
        .info()
        .map_err(|error| error.to_string())?
        .best_block
        .height;
    let mut found = 0;
    for height in from..=tip {
        let block = client.block_at(height).map_err(|error| error.to_string())?;
        for transaction in &block.transactions {
            let sent = ours.contains(&transaction.sender);
            let received = ours.contains(&transaction.recipient);
            if sent {
                println!(
                    "height {:>7}  sent      {} straw to {}, fee {}  ({})",
                    block.height,
                    format_straw(transaction.amount),
                    transaction.recipient,
                    format_straw(transaction.fee),
                    transaction.id
                );
                found += 1;
            }
            if received {
                println!(
                    "height {:>7}  received  {} straw from {}  ({})",
                    block.height,
                    format_straw(transaction.amount),
                    transaction.sender,
                    transaction.id
                );
                found += 1;
            }
        }
        if let Some(payouts) = &block.payouts {
            for payout in payouts
                .miners
                .iter()
                .filter(|payout| ours.contains(&payout.address))
            {
                println!(
                    "height {:>7}  mined     {} straw to {}, unlocks at height {}",
                    block.height,
                    format_straw(payout.amount),
                    payout.address,
                    payouts.unlocks_at_height
                );
                found += 1;
            }
        }
    }
    println!("{found} entries from height {from} to {tip}");
    Ok(())
}

fn run(options: &Options) -> Result<(), String> {
    let (command, args) = options
        .command
        .split_first()
        .expect("parse requires a command");
    match command.as_str() {
        "new-wallet" if args.is_empty() => new_wallet(options),
        "restore" => restore(options, args),
        "new-address" if args.is_empty() => new_address(options),
        "balance" if args.is_empty() => balance(options),
        "send" => send(options, args),
        "history" => history(options, args),
        _ => Err(USAGE.to_string()),
    }
}

fn main() -> ExitCode {
    let options = match parse(std::env::args().skip(1)) {
        Ok(options) => options,
        Err(Stop::Answer(answer)) => {
            println!("{answer}");
            sc_private_file::hold_a_lone_console();
            return ExitCode::SUCCESS;
        }
        Err(Stop::Mistake(message)) => {
            eprintln!("{message}");
            sc_private_file::hold_a_lone_console();
            return ExitCode::FAILURE;
        }
    };
    match run(&options) {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("{message}");
            sc_private_file::hold_a_lone_console();
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const PHRASE: &str = "one two three four five six seven eight nine ten eleven twelve \
                          thirteen fourteen fifteen sixteen seventeen eighteen nineteen \
                          twenty twentyone twentytwo twentythree twentyfour";

    #[test]
    fn at_a_terminal_the_words_wait_for_enter() {
        let mut out = Vec::new();
        let mut person = Cursor::new(b"\nanything after\n".to_vec());
        show_phrase(&mut out, PHRASE, Some(&mut person)).unwrap();
        let shown = String::from_utf8(out).unwrap();
        let words = shown.find("24. twentyfour").unwrap();
        let ask = shown
            .find("Write these 24 words down now. They are shown only once. Press Enter when you have them.")
            .unwrap();
        assert!(words < ask);
        // It read the one line Enter gave, and returned only then.
        assert_eq!(person.position(), 1);
    }

    #[test]
    fn without_a_terminal_the_words_do_not_wait() {
        let mut out = Vec::new();
        show_phrase(&mut out, PHRASE, None).unwrap();
        let shown = String::from_utf8(out).unwrap();
        assert!(shown.contains(" 1. one"));
        assert!(shown.contains("Write these 24 words down now. They are shown only once."));
        assert!(!shown.contains("Press Enter"));
    }
}
