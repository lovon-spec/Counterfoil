//! One validator as its own process.
//!
//!     counterfoil-validator --config <file> [--exit-on-stdin-eof]
//!
//! It reads the configuration (see `itl_node::config`), opens the pads and
//! fingerprint keys that already exist under the deployment directory, and
//! runs until it is told to stop. It generates no randomness of any kind.
//!
//! It stops, closing its links and making its pad erasures durable, on
//! SIGINT or SIGTERM, and, with `--exit-on-stdin-eof`, when its standard
//! input closes. A parent that holds the other end of that pipe can
//! therefore never leave it behind: if the parent goes away, so does the
//! pipe.
//!
//! While running it prints one `status` line a few times a second, and a
//! `final` line with each link's pad consumption when it stops. These
//! contain no secrets.

use itl_node::config::parse_validator_config;
use itl_node::validator::{spawn, ValidatorHandle};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);

/// Turn SIGINT and SIGTERM into a request to stop. The handler only stores
/// to an atomic, which is safe inside a signal handler. This is the one
/// place the validator needs `unsafe`: the standard library has no signal
/// API, and the project takes no external crates.
#[cfg(unix)]
mod signals {
    use super::STOP;
    use std::sync::atomic::Ordering;

    const SIGINT: i32 = 2;
    const SIGTERM: i32 = 15;

    extern "C" {
        fn signal(signum: i32, handler: usize) -> usize;
    }

    extern "C" fn on_signal(_: i32) {
        STOP.store(true, Ordering::SeqCst);
    }

    pub fn install() {
        let handler = on_signal as extern "C" fn(i32) as usize;
        // SAFETY: `signal` is the C library's; the handler is a valid
        // `extern "C"` function that touches nothing but an atomic.
        unsafe {
            signal(SIGINT, handler);
            signal(SIGTERM, handler);
        }
    }
}

#[cfg(not(unix))]
mod signals {
    pub fn install() {}
}

fn status_line(handle: &ValidatorHandle) -> String {
    let m = handle.metrics();
    let (peers, clients) = handle.pad_usage_split();
    let escrowed: u128 = m.escrows.iter().map(|(_, e)| e.amount as u128).sum();
    let balances: Vec<String> = m.balances.iter().map(|(account, balance)| format!("{account}:{balance}")).collect();
    format!(
        "status round={} height={} delivered={} peers={} total={} genesis={} escrowed={} escrows={} tracked={} refused={} \
         pad_peers={}:{} pad_clients={}:{} balances={}",
        m.round,
        m.height,
        m.last_delivered_round,
        handle.connected_peers(),
        m.total,
        m.genesis_supply,
        escrowed,
        m.escrows.len(),
        m.tracked_rounds,
        m.refused_messages,
        peers.mask_bytes,
        peers.enc_bytes,
        clients.mask_bytes,
        clients.enc_bytes,
        balances.join(",")
    )
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let mut config = None;
    let mut stdin_stops = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--config" => {
                i += 1;
                config = args.get(i).cloned();
            }
            "--exit-on-stdin-eof" => stdin_stops = true,
            other => return Err(format!("unknown argument `{other}`; usage: counterfoil-validator --config <file> [--exit-on-stdin-eof]")),
        }
        i += 1;
    }
    let path = config.ok_or("usage: counterfoil-validator --config <file> [--exit-on-stdin-eof]")?;
    let text = std::fs::read_to_string(&path).map_err(|e| format!("cannot read {path}: {e}"))?;
    let cfg = parse_validator_config(&text).map_err(|e| e.to_string())?;
    let (id, addr) = (cfg.id, cfg.validators[cfg.id as usize]);
    let listener = TcpListener::bind(addr).map_err(|e| format!("cannot listen on {addr}: {e}"))?;
    let handle = spawn(cfg, listener).map_err(|e| format!("cannot start validator {id}: {e}"))?;

    signals::install();
    if stdin_stops {
        std::thread::spawn(|| {
            let mut sink = [0u8; 256];
            let mut stdin = std::io::stdin();
            while matches!(stdin.read(&mut sink), Ok(n) if n > 0) {}
            STOP.store(true, Ordering::SeqCst);
        });
    }

    let mut out = std::io::stdout();
    // If nobody is reading the status lines any more, stop as well.
    let mut say = |line: String| writeln!(out, "{line}").and_then(|_| out.flush()).is_ok();
    let mut listening = say(format!("ready id={id} listen={addr} pid={}", std::process::id()));
    let mut ticks = 0u32;
    while listening && !STOP.load(Ordering::SeqCst) {
        std::thread::sleep(Duration::from_millis(25));
        ticks += 1;
        if ticks.is_multiple_of(4) {
            listening = say(status_line(&handle));
        }
    }

    let last = status_line(&handle);
    let links: Vec<String> =
        handle.shutdown().iter().map(|(party, used)| format!("{party}:{}:{}", used.mask_bytes, used.enc_bytes)).collect();
    let _ = writeln!(out, "{last}");
    let _ = writeln!(out, "final id={id} links={}", links.join(","));
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("counterfoil-validator: {e}");
            ExitCode::FAILURE
        }
    }
}
