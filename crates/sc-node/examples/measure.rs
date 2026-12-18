//! Measures one node's peak memory and CPU with real RandomX, as R29 in
//! DECISIONS.md asks: while it follows local miners, and while a new node
//! syncs from genesis.
//!
//! This program runs two mining nodes in its own process, on the loopback
//! address. It starts `scarecrowd` as a separate process that follows them
//! for the given time, then a second `scarecrowd` that syncs the chain they
//! made from genesis. It samples each `scarecrowd` every two seconds and
//! prints the figures.
//!
//! It reads `/proc`, so it runs on Linux only. The node itself does not.
//!
//! ```text
//! cargo build --release -p sc-node --bin scarecrowd --example measure
//! target/release/examples/measure --scarecrowd target/release/scarecrowd \
//!     --minutes 60 --threads 2
//! ```

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use sc_crypto::address_from_public_key;
use sc_crypto::ml_dsa_87::SigningKey;
use sc_net::{Config, Multiaddr, NodeHandle, SystemClock, start};
use sc_node::mining::{self, MiningStats};
use sc_pow::{ProofOfWork, SharedCaches, Verifier};
use sc_primitives::Address;
use sc_primitives::constants::SCHEME_ID_ML_DSA_87;

const SAMPLE_EVERY: Duration = Duration::from_secs(2);

struct Options {
    scarecrowd: PathBuf,
    minutes: u64,
    threads: usize,
}

fn parse() -> Result<Options, String> {
    let mut scarecrowd = None;
    let mut minutes = 60;
    let mut threads = 2;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--scarecrowd" => scarecrowd = Some(PathBuf::from(value()?)),
            "--minutes" => minutes = value()?.parse().map_err(|_| "--minutes: a number")?,
            "--threads" => threads = value()?.parse().map_err(|_| "--threads: a number")?,
            other => return Err(format!("unknown option {other}")),
        }
    }
    Ok(Options {
        scarecrowd: scarecrowd.ok_or("give --scarecrowd <path>")?,
        minutes,
        threads,
    })
}

fn test_address(fill: u8) -> Address {
    let key = SigningKey::from_seed(&[fill; 32]).expect("a seed makes a key");
    address_from_public_key(SCHEME_ID_ML_DSA_87, &key.public_key())
}

/// A mining node in this process.
fn start_miner(dir: &Path, seeds: Vec<Multiaddr>, caches: &SharedCaches) -> NodeHandle {
    let mut config = Config::testnet(Some(dir.to_path_buf()), seeds);
    config.listen = vec!["/ip4/127.0.0.1/tcp/0".parse().unwrap()];
    config.pow_workers = 1;
    let caches = caches.clone();
    let pow: sc_net::PowFactory =
        Arc::new(move || Box::new(Verifier::sharing(caches.clone())) as Box<dyn ProofOfWork>);
    start(config, pow, Arc::new(SystemClock)).expect("a mining node starts")
}

/// A `scarecrowd` process, with the best block height it last logged.
struct Daemon {
    child: Child,
    height: Arc<AtomicU64>,
}

fn start_daemon(binary: &Path, dir: &Path, seeds: &[Multiaddr], log: &Path) -> Daemon {
    let mut command = Command::new(binary);
    command
        .arg("--data-dir")
        .arg(dir)
        .arg("--listen")
        .arg("127.0.0.1:0");
    for seed in seeds {
        command.arg("--seed").arg(seed.to_string());
    }
    let mut child = command
        .env("NO_COLOR", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("scarecrowd starts");
    let height = Arc::new(AtomicU64::new(0));
    let stderr = child.stderr.take().unwrap();
    let seen = Arc::clone(&height);
    let mut file = std::fs::File::create(log).unwrap();
    std::thread::spawn(move || {
        for line in BufReader::new(stderr).lines() {
            let Ok(line) = line else { return };
            let _ = writeln!(file, "{line}");
            if line.contains("new best block")
                && let Some(rest) = line.split("height=").nth(1)
            {
                let digits: String = rest.chars().take_while(char::is_ascii_digit).collect();
                if let Ok(value) = digits.parse() {
                    seen.store(value, Ordering::Relaxed);
                }
            }
        }
    });
    Daemon { child, height }
}

/// One reading of a process.
#[derive(Clone, Copy)]
struct Reading {
    rss_kb: u64,
    peak_rss_kb: u64,
    cpu_ticks: u64,
}

fn read_process(pid: u32) -> Option<Reading> {
    let status = std::fs::read_to_string(format!("/proc/{pid}/status")).ok()?;
    let field = |name: &str| -> Option<u64> {
        let line = status.lines().find(|line| line.starts_with(name))?;
        line.split_whitespace().nth(1)?.parse().ok()
    };
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    // The fields after the command name, which is in parentheses.
    let after = stat.rsplit_once(')')?.1;
    let fields: Vec<&str> = after.split_whitespace().collect();
    // utime and stime are fields 14 and 15 of the whole line.
    let utime: u64 = fields.get(11)?.parse().ok()?;
    let stime: u64 = fields.get(12)?.parse().ok()?;
    Some(Reading {
        rss_kb: field("VmRSS:")?,
        peak_rss_kb: field("VmHWM:")?,
        cpu_ticks: utime + stime,
    })
}

fn clock_ticks() -> u64 {
    Command::new("getconf")
        .arg("CLK_TCK")
        .output()
        .ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .and_then(|text| text.trim().parse().ok())
        .unwrap_or(100)
}

/// The figures for one process over one phase, in whole units.
#[derive(Default)]
struct Figures {
    millis: u64,
    peak_rss_kb: u64,
    last_rss_kb: u64,
    cpu_millis: u64,
    /// Percent of one core, over two seconds and over a minute.
    peak_cpu_percent: u64,
    peak_cpu_percent_minute: u64,
}

impl Figures {
    fn mean_cpu_percent(&self) -> u64 {
        (self.cpu_millis * 100)
            .checked_div(self.millis)
            .unwrap_or(0)
    }
}

fn millis(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

/// Samples a process until `done` holds or the process ends.
fn sample(pid: u32, ticks: u64, mut done: impl FnMut(Duration) -> bool) -> Figures {
    let to_millis = |cpu_ticks: u64| cpu_ticks * 1000 / ticks;
    let start = Instant::now();
    let first = read_process(pid).expect("the process is running");
    let mut previous = (Instant::now(), first);
    let mut figures = Figures::default();
    let mut minute: Vec<(Instant, u64)> = vec![(Instant::now(), first.cpu_ticks)];
    loop {
        std::thread::sleep(SAMPLE_EVERY);
        let Some(reading) = read_process(pid) else {
            break;
        };
        let now = Instant::now();
        let elapsed = millis(now.duration_since(previous.0)).max(1);
        let used = to_millis(reading.cpu_ticks - previous.1.cpu_ticks);
        figures.peak_cpu_percent = figures.peak_cpu_percent.max(used * 100 / elapsed);
        minute.push((now, reading.cpu_ticks));
        minute.retain(|(at, _)| now.duration_since(*at) <= Duration::from_secs(61));
        if let Some((at, then)) = minute.first()
            && now.duration_since(*at) >= Duration::from_secs(55)
        {
            let span = millis(now.duration_since(*at)).max(1);
            let used = to_millis(reading.cpu_ticks - then);
            figures.peak_cpu_percent_minute =
                figures.peak_cpu_percent_minute.max(used * 100 / span);
        }
        figures.peak_rss_kb = reading.peak_rss_kb;
        figures.last_rss_kb = reading.rss_kb;
        figures.cpu_millis = to_millis(reading.cpu_ticks - first.cpu_ticks);
        figures.millis = millis(now.duration_since(start));
        previous = (now, reading);
        if done(start.elapsed()) {
            break;
        }
    }
    figures
}

fn print_figures(name: &str, figures: &Figures) {
    println!("{name}:");
    println!("  time                    {} s", figures.millis / 1000);
    println!(
        "  peak memory (VmHWM)     {} MB",
        figures.peak_rss_kb / 1024
    );
    println!(
        "  memory at the end       {} MB",
        figures.last_rss_kb / 1024
    );
    println!("  CPU time                {} s", figures.cpu_millis / 1000);
    println!(
        "  mean CPU                {} % of one core",
        figures.mean_cpu_percent()
    );
    println!(
        "  peak CPU over 2 s       {} % of one core",
        figures.peak_cpu_percent
    );
    println!(
        "  peak CPU over a minute  {} % of one core",
        figures.peak_cpu_percent_minute
    );
}

fn main() {
    let options = match parse() {
        Ok(options) => options,
        Err(message) => {
            eprintln!("{message}");
            std::process::exit(2);
        }
    };
    if !Path::new("/proc/self/status").exists() {
        eprintln!("this program reads /proc and runs on Linux only");
        std::process::exit(2);
    }
    let work = std::env::temp_dir().join(format!("scarecrow-measure-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work);
    std::fs::create_dir_all(&work).unwrap();
    let ticks = clock_ticks();

    // Two mining nodes, each with its own miner.
    let caches = SharedCaches::new();
    let first = start_miner(&work.join("miner-1"), Vec::new(), &caches);
    let second = start_miner(
        &work.join("miner-2"),
        vec![first.listen_address().clone()],
        &caches,
    );
    let seeds = vec![
        first.listen_address().clone(),
        second.listen_address().clone(),
    ];
    let stop = Arc::new(AtomicBool::new(false));
    let stats = Arc::new([MiningStats::default(), MiningStats::default()]);
    let miners: Vec<_> = [(first, 1u8), (second, 2u8)]
        .into_iter()
        .enumerate()
        .map(|(index, (node, fill))| {
            let stop = Arc::clone(&stop);
            let stats = Arc::clone(&stats);
            let threads = options.threads;
            std::thread::spawn(move || {
                let result = mining::run(
                    &node.client(),
                    test_address(fill),
                    threads,
                    Arc::new(SystemClock),
                    // The measurement's nodes may stand alone.
                    true,
                    &stop,
                    &stats[index],
                );
                if let Err(error) = result {
                    eprintln!("miner {index} stopped: {error}");
                }
                node
            })
        })
        .collect();

    // Phase 1: a node follows the miners.
    let follower = start_daemon(
        &options.scarecrowd,
        &work.join("follower"),
        &seeds,
        &work.join("follower.log"),
    );
    let length = Duration::from_secs(options.minutes * 60);
    let follow = sample(follower.child.id(), ticks, |elapsed| {
        eprint!(
            "\rfollowing: {:>5} s, follower at block {}   ",
            elapsed.as_secs(),
            follower.height.load(Ordering::Relaxed)
        );
        elapsed >= length
    });
    eprintln!();
    let tip = follower.height.load(Ordering::Relaxed);

    // Phase 2: a new node syncs from genesis while mining goes on.
    let newcomer = start_daemon(
        &options.scarecrowd,
        &work.join("newcomer"),
        &seeds,
        &work.join("newcomer.log"),
    );
    let sync = sample(newcomer.child.id(), ticks, |elapsed| {
        let height = newcomer.height.load(Ordering::Relaxed);
        eprint!(
            "\rsyncing: {:>5} s, block {height} of {tip}   ",
            elapsed.as_secs()
        );
        height >= tip || elapsed > Duration::from_secs(3600)
    });
    eprintln!();
    let synced = newcomer.height.load(Ordering::Relaxed);

    stop.store(true, Ordering::Relaxed);
    for mut daemon in [follower, newcomer] {
        let _ = daemon.child.kill();
        let _ = daemon.child.wait();
    }
    for miner in miners {
        if let Ok(node) = miner.join() {
            let _ = node.shutdown();
        }
    }

    let cpu = std::fs::read_to_string("/proc/cpuinfo")
        .ok()
        .and_then(|text| {
            text.lines()
                .find(|line| line.starts_with("model name"))
                .and_then(|line| line.split(':').nth(1))
                .map(|name| name.trim().to_string())
        })
        .unwrap_or_default();
    println!(
        "machine: {cpu}, {} threads",
        std::thread::available_parallelism().map_or(0, usize::from)
    );
    for (index, stats) in stats.iter().enumerate() {
        println!(
            "miner {}: {} threads, {} hashes, {} shares, {} blocks",
            index + 1,
            options.threads,
            stats.hashes.load(Ordering::Relaxed),
            stats.shares.load(Ordering::Relaxed),
            stats.blocks.load(Ordering::Relaxed),
        );
    }
    println!("chain at the end of phase 1: block {tip}");
    print_figures("phase 1, a node following the miners", &follow);
    println!("phase 2 synced to block {synced} of {tip}");
    print_figures("phase 2, a new node syncing from genesis", &sync);
    let _ = std::fs::remove_dir_all(&work);
}
