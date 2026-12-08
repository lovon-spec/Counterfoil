//! A four-validator Counterfoil committee on this machine, in one command.
//!
//!     cargo run --bin counterfoil-demo [-- --dir <path>] [--keep-dir] [--validator <binary>]
//!
//! The demo provisions pads, starts four `counterfoil-validator` processes
//! that talk over localhost TCP, and walks through a payment, a bonded
//! escrow settled by an arbitrator, and a validator crash, checking each
//! result as it goes. See `docs/demo.md`.
//!
//! DEMO ONLY. The pads are generated here from a seeded test generator.

use itl_ledger::{AccountId, Amount, EscrowId, Notice, Op, Outcome, Params, Reason};
use itl_node::client::{Client, ClientConfig};
use itl_node::config::render_validator_config;
use itl_node::deploy::{client_validator_dir, provision_validator, validator_client_dir, validator_peer_dir, Sizes};
use itl_node::validator::ValidatorConfig;
use itl_node::PadUsage;
use itl_pad::provision::Geometry;
use itl_testkit::TestRng;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, Command, ExitCode, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const N: usize = 4;
const F: usize = 1;
const ALICE: AccountId = 100;
const BOB: AccountId = 101;
const CUSTODIAN: AccountId = 102;
const COURT: AccountId = 103;
const FEES: AccountId = 900;
const OPENING: [(AccountId, Amount); 4] = [(ALICE, 1_000), (BOB, 500), (CUSTODIAN, 5_000), (COURT, 100)];
const FEE: Amount = 8;
const ROUND_TIMEOUT_MS: u64 = 1_000;
const IDLE_DELAY_MS: u64 = 100;
const PATIENCE: Duration = Duration::from_secs(40);

fn name(account: AccountId) -> String {
    match account {
        ALICE => "alice".into(),
        BOB => "bob".into(),
        CUSTODIAN => "custodian".into(),
        COURT => "court".into(),
        a if a >= FEES => format!("validator-{}", a - FEES),
        a => format!("account {a}"),
    }
}

fn row(label: &str, text: impl AsRef<str>) {
    println!("  {label:<21} {}", text.as_ref());
}

fn wait(what: &str, limit: Duration, done: impl Fn() -> bool) -> Result<Duration, String> {
    let start = Instant::now();
    while !done() {
        if start.elapsed() > limit {
            return Err(format!("timed out waiting for {what}"));
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    Ok(start.elapsed())
}

// ---------------------------------------------------------------------------
// The validator processes
// ---------------------------------------------------------------------------

/// What a validator last said about itself on its standard output.
#[derive(Clone, Debug, Default)]
struct Status {
    round: u64,
    peers: usize,
    total: u128,
    genesis: u128,
    escrowed: u128,
    pad: PadUsage,
    balances: BTreeMap<AccountId, Amount>,
}

fn parse_status(line: &str) -> Option<Status> {
    let fields: BTreeMap<&str, &str> = line.strip_prefix("status ")?.split(' ').filter_map(|f| f.split_once('=')).collect();
    let pair = |key: &str| -> Option<PadUsage> {
        let (masks, enc) = fields.get(key)?.split_once(':')?;
        Some(PadUsage { mask_bytes: masks.parse().ok()?, enc_bytes: enc.parse().ok()? })
    };
    let mut balances = BTreeMap::new();
    for entry in fields.get("balances")?.split(',').filter(|e| !e.is_empty()) {
        let (account, balance) = entry.split_once(':')?;
        balances.insert(account.parse().ok()?, balance.parse().ok()?);
    }
    Some(Status {
        round: fields.get("round")?.parse().ok()?,
        peers: fields.get("peers")?.parse().ok()?,
        total: fields.get("total")?.parse().ok()?,
        genesis: fields.get("genesis")?.parse().ok()?,
        escrowed: fields.get("escrowed")?.parse().ok()?,
        pad: pair("pad_peers")? + pair("pad_clients")?,
        balances,
    })
}

struct Process {
    child: Child,
    stdin: Option<ChildStdin>,
}

/// The validator processes. Dropping this kills every one still running, so
/// none is left behind however the demo ends.
struct Fleet {
    processes: Vec<Option<Process>>,
    status: Arc<Mutex<Vec<Option<Status>>>>,
    finals: Arc<Mutex<Vec<Option<String>>>>,
}

impl Drop for Fleet {
    fn drop(&mut self) {
        for process in self.processes.iter_mut().flatten() {
            let _ = process.child.kill();
            let _ = process.child.wait();
        }
    }
}

impl Fleet {
    fn spawn_one(
        binary: &Path,
        root: &Path,
        i: usize,
        status: Arc<Mutex<Vec<Option<Status>>>>,
        finals: Arc<Mutex<Vec<Option<String>>>>,
    ) -> Result<Process, String> {
        let config = root.join(format!("validator-{i}")).join("validator.conf");
        let mut child = Command::new(binary)
            .arg("--config")
            .arg(&config)
            .arg("--exit-on-stdin-eof")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("cannot start {}: {e}", binary.display()))?;
        let stdin = child.stdin.take();
        let stdout = child.stdout.take().ok_or("validator has no standard output")?;
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if let Some(parsed) = parse_status(&line) {
                    status.lock().unwrap()[i] = Some(parsed);
                } else if line.starts_with("final ") {
                    finals.lock().unwrap()[i] = Some(line);
                }
            }
        });
        Ok(Process { child, stdin })
    }

    fn start(binary: &Path, root: &Path) -> Result<Fleet, String> {
        let status = Arc::new(Mutex::new(vec![None; N]));
        let finals = Arc::new(Mutex::new(vec![None; N]));
        let mut fleet = Fleet { processes: Vec::new(), status: status.clone(), finals: finals.clone() };
        for i in 0..N {
            let process = Self::spawn_one(binary, root, i, status.clone(), finals.clone())?;
            fleet.processes.push(Some(process));
        }
        Ok(fleet)
    }

    /// Start a previously stopped or killed validator again from its persisted
    /// pads and state on disk.
    fn restart(&mut self, i: usize, binary: &Path, root: &Path) -> Result<(), String> {
        self.status.lock().unwrap()[i] = None;
        self.finals.lock().unwrap()[i] = None;
        let process = Self::spawn_one(binary, root, i, self.status.clone(), self.finals.clone())?;
        self.processes[i] = Some(process);
        Ok(())
    }

    fn pid(&self, i: usize) -> u32 {
        self.processes[i].as_ref().map_or(0, |p| p.child.id())
    }

    fn live(&self) -> Vec<usize> {
        (0..N).filter(|i| self.processes[*i].is_some()).collect()
    }

    fn status(&self, i: usize) -> Option<Status> {
        self.status.lock().unwrap()[i].clone()
    }

    /// Wait until every running validator reports a ledger satisfying `check`.
    fn wait_ledgers(&self, what: &str, check: impl Fn(&Status) -> bool) -> Result<Status, String> {
        let live = self.live();
        wait(what, PATIENCE, || live.iter().all(|i| self.status(*i).is_some_and(|s| check(&s))))?;
        Ok(self.status(live[0]).expect("checked"))
    }

    /// Pad consumed by all validators so far, as last reported, and the round.
    fn pad_and_round(&self) -> (u64, u64) {
        let all: Vec<Status> = (0..N).filter_map(|i| self.status(i)).collect();
        (all.iter().map(|s| s.pad.total()).sum(), all.iter().map(|s| s.round).max().unwrap_or(0))
    }

    /// Kill a validator outright, as a crash would.
    fn kill(&mut self, i: usize) {
        if let Some(mut process) = self.processes[i].take() {
            let _ = process.child.kill();
            let _ = process.child.wait();
        }
    }

    /// Ask a validator to stop by closing its standard input, and wait for
    /// it. Returns its exit status and its `final` line.
    fn stop(&mut self, i: usize) -> Result<(bool, String), String> {
        let mut process = self.processes[i].take().ok_or("validator already stopped")?;
        drop(process.stdin.take());
        let deadline = Instant::now() + Duration::from_secs(15);
        let exited = loop {
            match process.child.try_wait() {
                Ok(Some(status)) => break status,
                Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(10)),
                _ => {
                    let _ = process.child.kill();
                    let _ = process.child.wait();
                    return Err(format!("validator-{i} did not stop when asked"));
                }
            }
        };
        wait("the validator's last line", Duration::from_secs(5), || self.finals.lock().unwrap()[i].is_some())?;
        Ok((exited.success(), self.finals.lock().unwrap()[i].clone().expect("checked")))
    }
}

/// Find `counterfoil-validator`, building it first when run from the source
/// tree so that it matches this binary.
fn validator_binary(explicit: Option<PathBuf>) -> Result<PathBuf, String> {
    if let Some(path) = explicit.or_else(|| std::env::var_os("COUNTERFOIL_VALIDATOR").map(PathBuf::from)) {
        return Ok(path);
    }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let dir = exe.parent().ok_or("this binary has no directory")?;
    let candidate = dir.join(format!("counterfoil-validator{}", std::env::consts::EXE_SUFFIX));
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    if manifest.exists() {
        let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
        let mut build = Command::new(cargo);
        build.args(["build", "--quiet", "-p", "itl-node", "--bin", "counterfoil-validator", "--manifest-path"]).arg(&manifest);
        if dir.file_name().is_some_and(|n| n == "release") {
            build.arg("--release");
        }
        if let Some(target) = dir.parent() {
            build.arg("--target-dir").arg(target);
        }
        if let Ok(output) = build.output() {
            if !output.status.success() && !candidate.exists() {
                return Err(format!("building counterfoil-validator failed:\n{}", String::from_utf8_lossy(&output.stderr)));
            }
        }
    }
    if candidate.exists() {
        Ok(candidate)
    } else {
        Err("cannot find counterfoil-validator; build it with `cargo build -p itl-node --bin counterfoil-validator` \
             or pass --validator <path>"
            .into())
    }
}

// ---------------------------------------------------------------------------
// Setup
// ---------------------------------------------------------------------------

/// Removes the deployment directory when the demo ends, unless told to keep it.
struct Workdir {
    path: PathBuf,
    keep: bool,
}

impl Drop for Workdir {
    fn drop(&mut self) {
        if !self.keep {
            let _ = std::fs::remove_dir_all(&self.path);
        }
    }
}

fn free_addresses() -> Result<Vec<SocketAddr>, String> {
    // Bind to port 0 to let the system pick free ports, then release them
    // for the validators.
    let listeners: Vec<TcpListener> =
        (0..N).map(|_| TcpListener::bind("127.0.0.1:0")).collect::<Result<_, _>>().map_err(|e| e.to_string())?;
    listeners.iter().map(|l| l.local_addr().map_err(|e| e.to_string())).collect()
}

fn provision(root: &Path) -> Result<(), String> {
    let sizes = Sizes {
        validator: Geometry { keys: 2, masks: 16_384, enc_bytes: 512 * 1024 },
        client: Geometry { keys: 2, masks: 8_192, enc_bytes: 256 * 1024 },
    };
    let accounts: Vec<AccountId> = OPENING.iter().map(|(a, _)| *a).collect();
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64);
    // One thread per validator: each writes its own directories.
    std::thread::scope(|scope| {
        let workers: Vec<_> = (0..N as u32)
            .map(|i| {
                let (accounts, sizes) = (&accounts, &sizes);
                scope.spawn(move || provision_validator(root, i, N as u32, accounts, sizes, &mut TestRng::new(seed ^ (i as u64 + 1))))
            })
            .collect();
        workers.into_iter().try_for_each(|w| w.join().map_err(|_| "provisioning panicked".to_string())?.map_err(|e| e.to_string()))
    })
}

fn directory_size(path: &Path) -> u64 {
    let Ok(entries) = std::fs::read_dir(path) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.metadata() {
            Ok(m) if m.is_dir() => directory_size(&e.path()),
            Ok(m) => m.len(),
            Err(_) => 0,
        })
        .sum()
}

fn write_configs(root: &Path, addrs: &[SocketAddr]) -> Result<(), String> {
    for id in 0..N as u32 {
        let cfg = ValidatorConfig {
            id,
            f: F,
            root: root.to_path_buf(),
            validators: addrs.to_vec(),
            clients: OPENING.iter().map(|(a, _)| *a).collect(),
            params: Params::new((0..N as AccountId).map(|i| FEES + i).collect(), F),
            balances: OPENING.to_vec(),
            round_timeout_ms: ROUND_TIMEOUT_MS,
            idle_delay_ms: IDLE_DELAY_MS,
            observer: None,
        };
        let path = root.join(format!("validator-{id}")).join("validator.conf");
        std::fs::write(&path, render_validator_config(&cfg)).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The walkthrough
// ---------------------------------------------------------------------------

/// Submit `op` and wait until f + 1 validators have sent the same receipt.
fn settle(client: &mut Client, op: Op, expected: Outcome) -> Result<(Notice, Duration), String> {
    let start = Instant::now();
    client.submit(op);
    let wanted = |n: &Notice| matches!(n, Notice::Receipt { op: o, .. } if *o == op);
    match client.wait_for(PATIENCE, wanted) {
        Some(Notice::Receipt { outcome, round, .. }) if outcome == expected => {
            Ok((Notice::Receipt { op, outcome, round }, start.elapsed()))
        }
        Some(other) => Err(format!("{} expected {expected:?} but was told {other:?}", name(client.account()))),
        None => Err(format!("{} got no final receipt for {op:?}", name(client.account()))),
    }
}

fn agreeing(client: &Client, notice: &Notice) -> String {
    // Give the slower validators a moment; f + 1 were enough for finality.
    let _ = wait("more notices", Duration::from_millis(400), || client.matching(notice) == N);
    format!("confirmed by {} of {N} validators ({} needed)", client.matching(notice), F + 1)
}

fn change(before: &Status, after: &Status, accounts: &[AccountId]) -> String {
    let part = |a: &AccountId| format!("{} {} -> {}", name(*a), before.balances[a], after.balances[a]);
    accounts.iter().map(part).collect::<Vec<_>>().join(", ")
}

fn fee_split(before: &Status, after: &Status) -> String {
    let gains: Vec<String> = (0..N as AccountId)
        .map(|i| FEES + i)
        .filter(|a| after.balances[a] > before.balances[a])
        .map(|a| format!("{} +{}", name(a), after.balances[&a] - before.balances[&a]))
        .collect();
    gains.join(", ")
}

/// Check that the first `bytes` bytes of a pad file are zero.
fn erased(path: &Path, bytes: u64) -> Result<bool, String> {
    let mut prefix = Vec::new();
    let file = std::fs::File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
    file.take(bytes).read_to_end(&mut prefix).map_err(|e| e.to_string())?;
    Ok(prefix.len() as u64 == bytes && prefix.iter().all(|&b| b == 0))
}

/// Check one sending direction on disk: every consumed mask and pad byte is
/// zero, and the first unused mask is still there.
fn check_link(dir: &Path, used: PadUsage) -> Result<(), String> {
    let (masks, enc) = (dir.join("tx.masks"), dir.join("tx.enc"));
    if !erased(&masks, used.mask_bytes)? || !erased(&enc, used.enc_bytes)? {
        return Err(format!("consumed pad is still on disk in {}", dir.display()));
    }
    if erased(&masks, used.mask_bytes + 16)? {
        return Err(format!("an unused mask was erased in {}", dir.display()));
    }
    Ok(())
}

const USAGE: &str = "usage: counterfoil-demo [--dir <path>] [--keep-dir] [--validator <binary>]
  --dir <path>          put the pads and configuration there, and keep them
  --keep-dir            keep the temporary directory instead of removing it
  --validator <binary>  use this counterfoil-validator instead of building one";

struct Options {
    dir: Option<PathBuf>,
    keep: bool,
    validator: Option<PathBuf>,
}

fn options() -> Result<Options, String> {
    let mut opts = Options { dir: None, keep: false, validator: None };
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--dir" => opts.dir = Some(args.next().ok_or("--dir needs a path")?.into()),
            "--keep-dir" => opts.keep = true,
            "--validator" => opts.validator = Some(args.next().ok_or("--validator needs a path")?.into()),
            "--help" | "-h" => {
                println!("{USAGE}");
                std::process::exit(0);
            }
            _ => return Err(USAGE.into()),
        }
    }
    Ok(opts)
}

fn run() -> Result<(), String> {
    let opts = options()?;
    println!("Counterfoil demo: four validators and four accounts on this machine");
    println!("====================================================================");
    println!("DEMO ONLY. The pads for this run are generated here, from a seeded test");
    println!("generator. They protect nothing and must never carry real value. A real");
    println!("deployment needs physical entropy, delivered out of band.");

    // ---- Setup ----
    println!("\nSetting up");
    let binary = validator_binary(opts.validator)?;
    let keep = opts.keep || opts.dir.is_some();
    let path = opts.dir.unwrap_or_else(|| std::env::temp_dir().join(format!("counterfoil-demo-{}", std::process::id())));
    if path.exists() && std::fs::read_dir(&path).map_err(|e| e.to_string())?.next().is_some() {
        return Err(format!("{} exists and is not empty", path.display()));
    }
    std::fs::create_dir_all(&path).map_err(|e| e.to_string())?;
    let workdir = Workdir { path, keep };
    let root = workdir.path.as_path();
    row("directory", format!("{}{}", root.display(), if keep { " (kept afterwards)" } else { " (removed afterwards)" }));

    let started = Instant::now();
    provision(root)?;
    row(
        "pads",
        format!(
            "{} MB of pad for {N} validators and {} accounts, written in {} ms",
            directory_size(root) / (1 << 20),
            OPENING.len(),
            started.elapsed().as_millis()
        ),
    );
    let addrs = free_addresses()?;
    write_configs(root, &addrs)?;
    let mut fleet = Fleet::start(&binary, root)?;
    for (i, addr) in addrs.iter().enumerate() {
        row(&format!("validator-{i}"), format!("process {} listening on {addr}", fleet.pid(i)));
    }
    row("committee", format!("n = {N}, tolerates f = {F}, authorizes with q = {}, final at f + 1 = {}", 2 * F + 1, F + 1));

    let client = |account: AccountId| -> Result<Client, String> {
        let cfg = ClientConfig { account, f: F, root: root.to_path_buf(), validators: addrs.clone(), observer: None };
        Client::connect(cfg).map_err(|e| format!("{} cannot open its pads: {e}", name(account)))
    };
    let (mut alice, mut bob, mut custodian, mut court) = (client(ALICE)?, client(BOB)?, client(CUSTODIAN)?, client(COURT)?);
    let connecting = Instant::now();
    wait("every link to come up", PATIENCE, || {
        [&alice, &bob, &custodian, &court].iter().all(|c| c.connected() == N)
            && (0..N).all(|i| fleet.status(i).is_some_and(|s| s.peers == N - 1))
    })?;
    row("links", format!("every validator and client connected after {} ms", connecting.elapsed().as_millis()));
    let genesis: u128 = OPENING.iter().map(|(_, b)| *b as u128).sum();
    let opening = fleet.wait_ledgers("the opening balances", |s| s.total == genesis)?;
    row("opening balances", OPENING.iter().map(|(a, b)| format!("{} {b}", name(*a))).collect::<Vec<_>>().join(", "));

    // ---- Step 1 ----
    println!("\nStep 1. alice pays bob 250, with a fee of {FEE}");
    let (pad_before, round_before) = fleet.pad_and_round();
    let alice_before = alice.pad_usage();
    let payment = Op::Transfer { from: ALICE, to: BOB, amount: 250, fee: FEE, nonce: 0 };
    let (receipt, latency) = settle(&mut alice, payment, Outcome::Applied)?;
    let Notice::Receipt { round, .. } = receipt else { unreachable!() };
    row("final at alice", format!("receipt Applied in round {round}, {} ms after the request", latency.as_millis()));
    row("", agreeing(&alice, &receipt));
    let credit = bob.wait_for(PATIENCE, |n| matches!(n, Notice::Credit { op, .. } if *op == payment)).ok_or("bob got no credit notice")?;
    row("final at bob", format!("credit notice for 250; {}", agreeing(&bob, &credit)));
    let after1 = fleet.wait_ledgers("the payment on every ledger", |s| s.balances[&ALICE] == 742 && s.balances[&BOB] == 750)?;
    row("balances", change(&opening, &after1, &[ALICE, BOB]));
    row("fee of 8", format!("{} (the validators that vouched)", fee_split(&opening, &after1)));
    std::thread::sleep(Duration::from_millis(250));
    let (pad_after, round_after) = fleet.pad_and_round();
    let alice_used = alice.pad_usage() - alice_before;
    row(
        "pad consumed",
        format!("alice {} bytes ({} masks, {} encryption), acknowledgements included", alice_used.total(), alice_used.mask_bytes, alice_used.enc_bytes),
    );
    row("", format!("committee about {} bytes over {} rounds", pad_after - pad_before, round_after - round_before));

    // ---- Step 2 ----
    println!("\nStep 2. custodian posts a bond of 1000 for bob; court is the arbitrator");
    let bond = EscrowId { depositor: CUSTODIAN, nonce: 0 };
    let post = Op::OpenEscrow { from: CUSTODIAN, beneficiary: BOB, arbitrator: COURT, amount: 1_000, fee: FEE, expires_at_round: 0, nonce: 0 };
    let (_, latency) = settle(&mut custodian, post, Outcome::Applied)?;
    row("bond posted", format!("escrow (custodian, 0) holds 1000, no expiry; final after {} ms", latency.as_millis()));
    for (who, client) in [("bob", &mut bob), ("court", &mut court)] {
        let opened = client
            .wait_for(PATIENCE, |n| matches!(n, Notice::EscrowOpened { id, .. } if *id == bond))
            .ok_or(format!("{who} was not told about the bond"))?;
        row(&format!("{who} is told"), format!("EscrowOpened; {}", agreeing(client, &opened)));
    }
    let locked = fleet.wait_ledgers("the bond on every ledger", |s| s.escrowed == 1_000)?;
    row("ledger", format!("custodian {} -> {}, 1000 held in escrow, supply still {}", after1.balances[&CUSTODIAN], locked.balances[&CUSTODIAN], locked.total));

    let grab = Op::RefundEscrow { from: CUSTODIAN, escrow_id: bond, fee: FEE, nonce: 1 };
    let (_, latency) = settle(&mut custodian, grab, Outcome::Rejected(Reason::NotExpired))?;
    row("custodian withdraws", format!("refused: Rejected(NotExpired), final after {} ms", latency.as_millis()));
    let still = fleet.wait_ledgers("the refusal on every ledger", |s| s.balances[&CUSTODIAN] == 5_000 - 1_000 - 2 * FEE)?;
    row("", format!("the bond stays locked ({} in escrow); the attempt cost its fee of {FEE}", still.escrowed));

    let ruling = Op::ResolveEscrow { from: COURT, escrow_id: bond, beneficiary_amount: 400, fee: FEE, nonce: 0 };
    let (_, latency) = settle(&mut court, ruling, Outcome::Applied)?;
    row("court rules", format!("400 to bob, 600 back to custodian; final after {} ms", latency.as_millis()));
    for (who, client) in [("bob", &mut bob), ("custodian", &mut custodian)] {
        let closed = client
            .wait_for(PATIENCE, |n| matches!(n, Notice::EscrowClosed { id, .. } if *id == bond))
            .ok_or(format!("{who} was not told about the ruling"))?;
        if !matches!(closed, Notice::EscrowClosed { to_beneficiary: 400, to_depositor: 600, by: COURT, .. }) {
            return Err(format!("{who} was told something else: {closed:?}"));
        }
        row(&format!("{who} is told"), format!("EscrowClosed 400 / 600 by court; {}", agreeing(client, &closed)));
    }
    let after2 = fleet.wait_ledgers("the ruling on every ledger", |s| s.escrowed == 0 && s.balances[&BOB] == 1_150)?;
    row("balances", change(&after1, &after2, &[BOB, CUSTODIAN, COURT]));

    // ---- Step 3 ----
    println!("\nStep 3. validator-3 crashes; bob pays alice 100");
    let pid = fleet.pid(3);
    fleet.kill(3);
    row("validator-3", format!("process {pid} killed; three of four validators remain"));
    let back = Op::Transfer { from: BOB, to: ALICE, amount: 100, fee: FEE, nonce: 0 };
    let (receipt, latency) = settle(&mut bob, back, Outcome::Applied)?;
    row("final at bob", format!("receipt Applied, {} ms after the request", latency.as_millis()));
    row("", agreeing(&bob, &receipt));
    row("", "(slower: each round the dead validator should have led has to time out)");
    let after3 = fleet.wait_ledgers("the payment on the three ledgers", |s| s.balances[&ALICE] == 842 && s.balances[&BOB] == 1_042)?;
    row("balances", change(&after2, &after3, &[BOB, ALICE]));

    // ---- Step 4 ----
    println!("\nStep 4. validator-3 restarts from disk and catches up via checkpoints");
    let last_of_dead = fleet.status(3).map_or(0, |s| s.pad.total());
    let catchup_started = Instant::now();
    fleet.restart(3, &binary, root)?;
    row("validator-3", format!("process {} restarted from pads and state on disk", fleet.pid(3)));
    let after4 = fleet.wait_ledgers("validator-3 to catch up to the committee", |s| {
        s.peers == N - 1 && s.balances == after3.balances && s.escrowed == 0 && s.total == genesis
    })?;
    row("caught up", format!("all four validators agree on balances and supply after {} ms", catchup_started.elapsed().as_millis()));

    // ---- Summary ----
    println!("\nSummary");
    let mut client_pad = PadUsage::default();
    let mut links_checked = 0;
    for client in [alice, bob, custodian, court] {
        let account = client.account();
        for (validator, used) in client.shutdown() {
            check_link(&client_validator_dir(root, account, validator), used)?;
            client_pad = client_pad + used;
            links_checked += 1;
        }
    }
    let finals: Vec<Status> = (0..N).filter_map(|i| fleet.status(i)).collect();
    let mut committee_pad = PadUsage::default();
    let mut restarted_pad = PadUsage::default();
    for i in 0..N as u32 {
        let (clean, line) = fleet.stop(i as usize)?;
        if !clean {
            return Err(format!("validator-{i} exited with an error"));
        }
        let links = line.split("links=").nth(1).ok_or("malformed final line")?;
        for link in links.split(',').filter(|l| !l.is_empty()) {
            let parts: Vec<u64> = link.split(':').filter_map(|p| p.parse().ok()).collect();
            let [party, mask_bytes, enc_bytes] = parts[..] else { return Err("malformed final line".into()) };
            let used = PadUsage { mask_bytes, enc_bytes };
            let dir = if party < (1 << 30) {
                validator_peer_dir(root, i, party as u32)
            } else {
                validator_client_dir(root, i, (party & ((1 << 30) - 1)) as AccountId)
            };
            if i < 3 {
                check_link(&dir, used)?;
                committee_pad = committee_pad + used;
                links_checked += 1;
            } else {
                // validator-3 restarted after a crash, so its pad files also
                // have its first life plus crash-recovery skip margin erased.
                let (masks, enc) = (dir.join("tx.masks"), dir.join("tx.enc"));
                if !erased(&masks, used.mask_bytes)? || !erased(&enc, used.enc_bytes)? {
                    return Err(format!("consumed pad is still on disk in {}", dir.display()));
                }
                restarted_pad = restarted_pad + used;
                links_checked += 1;
            }
        }
    }
    row("validators 0..3", "all four stopped when asked, each with exit status 0");
    row("pad consumed", format!("clients {} bytes ({} masks, {} encryption)", client_pad.total(), client_pad.mask_bytes, client_pad.enc_bytes));
    row(
        "",
        format!(
            "validators 0-2 {} bytes ({} masks, {} encryption); validator-3 about {} before crash + {} after restart",
            committee_pad.total(),
            committee_pad.mask_bytes,
            committee_pad.enc_bytes,
            last_of_dead,
            restarted_pad.total()
        ),
    );
    row(
        "erased on disk",
        format!(
            "all {} consumed bytes are zero in the pad files of {links_checked} links,",
            client_pad.total() + committee_pad.total() + restarted_pad.total()
        ),
    );
    row("", "and in each steady link the next unused mask is intact");

    let expected: BTreeMap<AccountId, Amount> = [(ALICE, 842), (BOB, 1_042), (CUSTODIAN, 4_584), (COURT, 92)].into();
    let fees: Amount = (0..N as AccountId).map(|i| after4.balances[&(FEES + i)]).sum();
    for status in &finals {
        let same = expected.iter().all(|(a, b)| status.balances[a] == *b);
        if !same || status.total != genesis || status.genesis != genesis || status.escrowed != 0 || status.balances != after4.balances {
            return Err(format!("a validator ended with a different ledger: {status:?}"));
        }
    }
    row("final balances", expected.iter().map(|(a, b)| format!("{} {b}", name(*a))).collect::<Vec<_>>().join(", "));
    row("", format!("validators hold {fees} in fees: {}", fee_split(&opening, &after4)));
    row(
        "supply conserved",
        format!("{genesis} at genesis = {} in accounts + {fees} in fees + 0 in escrow, on all four ledgers", genesis - fees as u128),
    );
    println!("\nAll checks passed.");
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("\nFAILED: {e}");
            ExitCode::FAILURE
        }
    }
}
