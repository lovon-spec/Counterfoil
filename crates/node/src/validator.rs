//! A validator process: consensus and the ledger, driven by messages from
//! peer validators and clients over links, and by round timers.
//!
//! One thread owns the consensus node and the ledger and handles one event
//! at a time, so their logic stays as deterministic as in the simulator.
//! Links have their own threads and hand messages over through a queue.

use crate::deploy::{open_channel, validator_client_dir, validator_peer_dir};
use crate::link::{serve, FrameObserver, Link, LinkStats, Role};
use crate::wire::{decode_msg, decode_op, encode_msg, encode_notice, msg_must_be_encrypted, MSG_CONSENSUS, MSG_NOTICE, MSG_REQUEST};
use crate::{client_party, validator_party, NodeError, PadUsage};
use itl_consensus::{Config, Node as Consensus, Output, PolyFingerprinter};
use itl_ledger::{AccountId, Amount, Escrow, EscrowId, Ledger, Params, Validator};
use itl_pad::provision::FingerprintKey;
use itl_primitives::Fp127;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};
use std::net::{SocketAddr, TcpListener};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

pub struct ValidatorConfig {
    pub id: u32,
    /// Byzantine validators tolerated; the committee has `validators.len()`
    /// members and needs at least `3f + 1`.
    pub f: usize,
    /// The deployment directory; see `deploy`.
    pub root: PathBuf,
    /// Where each validator listens, indexed by validator id.
    pub validators: Vec<SocketAddr>,
    /// Client accounts this validator shares pads with.
    pub clients: Vec<AccountId>,
    /// Ledger genesis: parameters and opening balances.
    pub params: Params,
    pub balances: Vec<(AccountId, Amount)>,
    /// Round timer in milliseconds. Must exceed `idle_delay_ms` plus seven
    /// times the worst message delay.
    pub round_timeout_ms: u64,
    /// How long a leader with nothing to propose waits, in milliseconds.
    /// This sets how much pad an idle committee spends.
    pub idle_delay_ms: u64,
    /// Sees every frame this validator seals. For tests and audits.
    pub observer: Option<FrameObserver>,
}

/// A snapshot of what a validator knows and has spent. Contains no secrets.
#[derive(Clone, Debug, Default)]
pub struct Metrics {
    /// The consensus round this validator is in.
    pub round: u64,
    /// Blocks applied to the ledger.
    pub height: u64,
    pub last_delivered_round: u64,
    pub balances: BTreeMap<AccountId, Amount>,
    pub escrows: Vec<(EscrowId, Escrow)>,
    /// Balances plus open escrows now, and at genesis. Always equal.
    pub total: u128,
    pub genesis_supply: u128,
    /// Consensus rounds this validator still holds state for.
    pub tracked_rounds: usize,
    /// Messages refused because they were malformed or not encrypted when
    /// they had to be.
    pub refused_messages: u64,
}

enum Event {
    Peer(u32, Vec<u8>, bool),
    Request(AccountId, Vec<u8>, bool),
    Stop,
}

pub struct ValidatorHandle {
    id: u32,
    metrics: Arc<Mutex<Metrics>>,
    peers: BTreeMap<u32, Arc<Link>>,
    clients: BTreeMap<AccountId, Arc<Link>>,
    events: mpsc::Sender<Event>,
    stop: Arc<AtomicBool>,
    threads: Vec<JoinHandle<()>>,
}

impl ValidatorHandle {
    pub fn id(&self) -> u32 {
        self.id
    }

    pub fn metrics(&self) -> Metrics {
        self.metrics.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    fn links(&self) -> impl Iterator<Item = &Arc<Link>> {
        self.peers.values().chain(self.clients.values())
    }

    /// Peer validators this one currently has a working link to.
    pub fn connected_peers(&self) -> usize {
        self.peers.values().filter(|l| l.is_connected()).count()
    }

    /// Pad this validator has consumed by sending, over all its links.
    pub fn pad_usage(&self) -> PadUsage {
        self.links().map(|l| l.pad_usage()).fold(PadUsage::default(), |a, b| a + b)
    }

    /// Pad consumed on the links to peer validators and to clients, separately.
    pub fn pad_usage_split(&self) -> (PadUsage, PadUsage) {
        let sum = |links: &mut dyn Iterator<Item = &Arc<Link>>| links.map(|l| l.pad_usage()).fold(PadUsage::default(), |a, b| a + b);
        (sum(&mut self.peers.values()), sum(&mut self.clients.values()))
    }

    /// Masks left on the link that has the fewest, with the peer's party id.
    pub fn lowest_pad(&self) -> Option<(u32, u64)> {
        self.links().map(|l| (l.peer(), l.pad_inventory().masks_left)).min_by_key(|(_, left)| *left)
    }

    pub fn link_stats(&self) -> Vec<(u32, LinkStats)> {
        self.links().map(|l| (l.peer(), l.stats())).collect()
    }

    /// Cut every connection of this validator, as a network fault would.
    /// The links reconnect on their own.
    pub fn sever_links(&self) {
        for link in self.links() {
            link.sever();
        }
    }

    /// Stop the validator: its threads end, its sockets close and its pad
    /// erasures are made durable. Returns the pad each link consumed by
    /// sending, by the peer's party id, final now that nothing is sent.
    pub fn shutdown(mut self) -> Vec<(u32, PadUsage)> {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.events.send(Event::Stop);
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
        for link in self.links() {
            link.shutdown();
        }
        self.links().map(|l| (l.peer(), l.pad_usage())).collect()
    }
}

/// Start a validator on an already bound listener.
pub fn spawn(cfg: ValidatorConfig, listener: TcpListener) -> Result<ValidatorHandle, NodeError> {
    let n = cfg.validators.len();
    if n < 3 * cfg.f + 1 || cfg.id as usize >= n || cfg.params.validators.len() != n {
        return Err(NodeError::Config("the committee must have at least 3f + 1 validators, all with a fee account"));
    }
    if cfg.round_timeout_ms <= cfg.idle_delay_ms {
        return Err(NodeError::Config("the round timeout must exceed the idle delay"));
    }
    let (events, inbox) = mpsc::channel();

    // Links to the other validators. The lower id dials.
    let mut peers = BTreeMap::new();
    let mut keys = vec![Fp127::new(1); n];
    for j in (0..n as u32).filter(|j| *j != cfg.id) {
        let dir = validator_peer_dir(&cfg.root, cfg.id, j);
        keys[j as usize] = FingerprintKey::read(&dir)?.element();
        let channel = open_channel(&dir, validator_party(cfg.id), validator_party(j))?;
        let role = if cfg.id < j { Role::Dial(cfg.validators[j as usize]) } else { Role::Accept };
        let tx = events.clone();
        let deliver = Box::new(move |msg_type: u8, payload: Vec<u8>, encrypted: bool| {
            if msg_type == MSG_CONSENSUS {
                let _ = tx.send(Event::Peer(j, payload, encrypted));
            }
        });
        peers.insert(j, Link::spawn(validator_party(cfg.id), validator_party(j), channel, role, deliver, cfg.observer.clone()));
    }
    // Links to clients, which always dial.
    let mut clients = BTreeMap::new();
    for &account in &cfg.clients {
        let dir = validator_client_dir(&cfg.root, cfg.id, account);
        let channel = open_channel(&dir, validator_party(cfg.id), client_party(account))?;
        let tx = events.clone();
        let deliver = Box::new(move |msg_type: u8, payload: Vec<u8>, encrypted: bool| {
            if msg_type == MSG_REQUEST {
                let _ = tx.send(Event::Request(account, payload, encrypted));
            }
        });
        let link = Link::spawn(validator_party(cfg.id), client_party(account), channel, Role::Accept, deliver, cfg.observer.clone());
        clients.insert(account, link);
    }

    let stop = Arc::new(AtomicBool::new(false));
    let by_party: BTreeMap<u32, Arc<Link>> = peers
        .iter()
        .map(|(j, l)| (validator_party(*j), l.clone()))
        .chain(clients.iter().map(|(a, l)| (client_party(*a), l.clone())))
        .collect();
    let acceptor = {
        let stop = stop.clone();
        thread::spawn(move || serve(listener, by_party, stop))
    };

    let consensus_cfg = Config { n, f: cfg.f, round_timeout: cfg.round_timeout_ms };
    let mut consensus = Consensus::new(cfg.id, consensus_cfg, PolyFingerprinter::new(keys));
    consensus.set_idle_delay(cfg.idle_delay_ms);
    let app = Validator::new(cfg.id, Ledger::new(cfg.params.clone(), &cfg.balances));
    let metrics = Arc::new(Mutex::new(Metrics::default()));
    let core = Core {
        cfg: consensus_cfg,
        consensus,
        app,
        peers: peers.clone(),
        clients: clients.clone(),
        timers: BinaryHeap::new(),
        metrics: metrics.clone(),
        height: 0,
        last_delivered_round: 0,
        refused: 0,
    };
    let driver = thread::spawn(move || core.run(inbox));

    Ok(ValidatorHandle { id: cfg.id, metrics, peers, clients, events, stop, threads: vec![acceptor, driver] })
}

struct Core {
    cfg: Config,
    consensus: Consensus<PolyFingerprinter>,
    app: Validator,
    peers: BTreeMap<u32, Arc<Link>>,
    clients: BTreeMap<AccountId, Arc<Link>>,
    timers: BinaryHeap<Reverse<(Instant, u64)>>,
    metrics: Arc<Mutex<Metrics>>,
    height: u64,
    last_delivered_round: u64,
    refused: u64,
}

impl Core {
    fn run(mut self, inbox: mpsc::Receiver<Event>) {
        let outputs = self.consensus.start();
        self.handle(outputs);
        loop {
            let now = Instant::now();
            let wait = self.timers.peek().map_or(Duration::from_millis(100), |Reverse((at, _))| {
                at.saturating_duration_since(now).min(Duration::from_millis(100))
            });
            match inbox.recv_timeout(wait) {
                Ok(Event::Peer(from, bytes, encrypted)) => match decode_msg(&bytes) {
                    // A message that had to be encrypted and was not is refused.
                    Some(msg) if encrypted || !msg_must_be_encrypted(&msg) => {
                        let outputs = self.consensus.on_message(from, msg);
                        self.handle(outputs);
                    }
                    _ => self.refused += 1,
                },
                Ok(Event::Request(account, bytes, encrypted)) => match decode_op(&bytes) {
                    Some(op) if encrypted => {
                        self.app.on_request(account, op);
                        self.handle(Vec::new());
                    }
                    _ => self.refused += 1,
                },
                Ok(Event::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                Err(RecvTimeoutError::Timeout) => {}
            }
            let now = Instant::now();
            while self.timers.peek().is_some_and(|Reverse((at, _))| *at <= now) {
                let Reverse((_, id)) = self.timers.pop().expect("peeked");
                let outputs = self.consensus.on_timer(id);
                self.handle(outputs);
            }
            self.publish();
        }
    }

    fn handle(&mut self, outputs: Vec<Output>) {
        for output in outputs {
            match output {
                Output::Send { to, msg } => {
                    if let Some(link) = self.peers.get(&to) {
                        link.send(MSG_CONSENSUS, encode_msg(&msg), msg_must_be_encrypted(&msg));
                    }
                }
                Output::SetTimer { round, after } => {
                    self.timers.push(Reverse((Instant::now() + Duration::from_millis(after), round)));
                }
                Output::Deliver { round, block } => {
                    self.height += 1;
                    self.last_delivered_round = round;
                    for (account, notice) in self.app.on_block(round, self.cfg.leader(round), &block) {
                        if let Some(link) = self.clients.get(&account) {
                            link.send(MSG_NOTICE, encode_notice(&notice), true);
                        }
                    }
                }
            }
        }
        // Whatever changed, say what this validator now wants to propose.
        self.consensus.set_proposal(self.app.next_block());
    }

    fn publish(&self) {
        let ledger = self.app.ledger();
        let mut m = self.metrics.lock().unwrap_or_else(|e| e.into_inner());
        m.round = self.consensus.current_round();
        m.height = self.height;
        m.last_delivered_round = self.last_delivered_round;
        m.balances = ledger.balances();
        m.escrows = ledger.escrows().map(|(id, e)| (id, *e)).collect();
        m.total = ledger.total();
        m.genesis_supply = ledger.genesis_supply();
        m.tracked_rounds = self.consensus.tracked_rounds();
        m.refused_messages = self.refused;
    }
}
