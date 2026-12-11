//! A four-validator committee and its clients as real threads on real
//! localhost TCP sockets, with pads in files on disk: every frame is
//! authenticated with a Wegman-Carter MAC and, where required, encrypted
//! with one-time pad, exactly as in a deployment.
//!
//! Each test watches every frame every party seals and fails if any mask or
//! any pad byte is ever used twice.

use itl_ledger::{AccountId, Amount, EscrowId, Notice, Op, Outcome, Params, Reason};
use itl_node::client::{Client, ClientConfig};
use itl_node::deploy::{provision, Sizes};
use itl_node::link::FrameObserver;
use itl_node::validator::{spawn, ValidatorConfig, ValidatorHandle};
use itl_node::PadUsage;
use itl_pad::provision::Geometry;
use itl_testkit::TestRng;
use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const N: usize = 4;
const F: usize = 1;
const FEES: AccountId = 900;
const FEE: Amount = 8;
const LONG: Duration = Duration::from_secs(40);

/// Last sequence number, end of the encryption pad used, and the frame.
type LastFrame = (u64, u64, Vec<u8>);

/// Checks, frame by frame, that no sender ever reuses a mask or pad bytes.
#[derive(Default)]
struct PadWatch {
    /// Per (sender, receiver): last sequence number, end of the encryption
    /// pad used so far, and the last frame.
    links: Mutex<BTreeMap<(u32, u32), LastFrame>>,
    violations: Mutex<Vec<String>>,
    frames: Mutex<u64>,
}

impl PadWatch {
    fn see(&self, from: u32, to: u32, frame: &[u8]) {
        let encrypted = frame[1] & 1 == 1;
        let seq = u64::from_le_bytes(frame[16..24].try_into().unwrap());
        let offset = u64::from_le_bytes(frame[24..32].try_into().unwrap());
        let len = u32::from_le_bytes(frame[32..36].try_into().unwrap()) as u64;
        *self.frames.lock().unwrap() += 1;
        let mut links = self.links.lock().unwrap();
        let complain = |what: String| self.violations.lock().unwrap().push(format!("{from}->{to}: {what}"));
        match links.get_mut(&(from, to)) {
            None => {
                links.insert((from, to), (seq, if encrypted { offset + len } else { 0 }, frame.to_vec()));
            }
            Some((last_seq, pad_end, last_frame)) => {
                if seq == *last_seq {
                    // Only the unanswered opening hello may be sent again,
                    // and then it is the same frame, byte for byte.
                    if frame != last_frame.as_slice() {
                        complain(format!("mask {seq} used for two different frames"));
                    }
                    return;
                }
                if seq < *last_seq {
                    complain(format!("mask {seq} used after mask {last_seq}"));
                }
                if encrypted {
                    if offset < *pad_end {
                        complain(format!("pad bytes at {offset} reused; {pad_end} already consumed"));
                    }
                    *pad_end = offset + len;
                }
                *last_seq = seq;
                *last_frame = frame.to_vec();
            }
        }
    }

    fn assert_clean(&self) {
        let violations = self.violations.lock().unwrap();
        assert!(violations.is_empty(), "pad reuse: {:?}", &violations[..violations.len().min(5)]);
        assert!(*self.frames.lock().unwrap() > 100);
    }
}

struct Committee {
    root: PathBuf,
    addrs: Vec<SocketAddr>,
    validators: Vec<Option<ValidatorHandle>>,
    watch: Arc<PadWatch>,
    accounts: Vec<(AccountId, Amount)>,
}

impl Committee {
    /// Provision pads on disk for four validators and the given accounts,
    /// and start the validators.
    fn start(name: &str, accounts: &[(AccountId, Amount)]) -> Committee {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let sizes = Sizes {
            validator: Geometry { keys: 2, masks: 40_000, enc_bytes: 1 << 20 },
            client: Geometry { keys: 2, masks: 16_384, enc_bytes: 256 * 1024 },
        };
        let ids: Vec<AccountId> = accounts.iter().map(|(a, _)| *a).collect();
        // A test stands in for the physical source with a seeded generator.
        provision(&root, N as u32, &ids, &sizes, &mut TestRng::new(name.len() as u64)).unwrap();

        let listeners: Vec<TcpListener> = (0..N).map(|_| TcpListener::bind("127.0.0.1:0").unwrap()).collect();
        let addrs = listeners.iter().map(|l| l.local_addr().unwrap()).collect();
        let mut committee =
            Committee { root, addrs, validators: Vec::new(), watch: Arc::new(PadWatch::default()), accounts: accounts.to_vec() };
        for (i, listener) in listeners.into_iter().enumerate() {
            let handle = committee.spawn_validator(i as u32, listener);
            committee.validators.push(Some(handle));
        }
        committee
    }

    fn observer(&self) -> Option<FrameObserver> {
        let watch = self.watch.clone();
        Some(Arc::new(move |from, to, frame: &[u8]| watch.see(from, to, frame)))
    }

    fn spawn_validator(&self, id: u32, listener: TcpListener) -> ValidatorHandle {
        let cfg = ValidatorConfig {
            id,
            f: F,
            root: self.root.clone(),
            validators: self.addrs.clone(),
            clients: self.accounts.iter().map(|(a, _)| *a).collect(),
            params: Params::new((0..N as AccountId).map(|i| FEES + i).collect(), F),
            balances: self.accounts.clone(),
            round_timeout_ms: 2_000,
            idle_delay_ms: 40,
            observer: self.observer(),
        };
        spawn(cfg, listener).unwrap()
    }

    fn client(&self, account: AccountId) -> Client {
        let cfg = ClientConfig { account, f: F, root: self.root.clone(), validators: self.addrs.clone(), observer: self.observer() };
        Client::connect(cfg).unwrap()
    }

    fn live(&self) -> impl Iterator<Item = &ValidatorHandle> {
        self.validators.iter().flatten()
    }

    fn wait_connected(&self, clients: &[&Client]) {
        let peers = self.live().count() - 1;
        wait_until("everyone to connect", || {
            self.live().all(|v| v.connected_peers() == peers) && clients.iter().all(|c| c.connected() == self.live().count())
        });
    }

    /// Wait until every live validator's ledger satisfies `check`.
    fn wait_ledgers(&self, what: &str, check: impl Fn(&BTreeMap<AccountId, Amount>) -> bool) {
        wait_until(what, || self.live().all(|v| check(&v.metrics().balances)));
    }

    fn pad(&self, clients: &[&Client]) -> PadUsage {
        let validators = self.live().map(|v| v.pad_usage()).fold(PadUsage::default(), |a, b| a + b);
        clients.iter().map(|c| c.pad_usage()).fold(validators, |a, b| a + b)
    }

    fn round(&self) -> u64 {
        self.live().map(|v| v.metrics().round).max().unwrap()
    }

    /// Pad the committee spends per round when nobody asks for anything.
    fn idle_cost_per_round(&self, clients: &[&Client]) -> f64 {
        let (pad, round) = (self.pad(clients), self.round());
        std::thread::sleep(Duration::from_millis(800));
        (self.pad(clients) - pad).total() as f64 / (self.round() - round).max(1) as f64
    }

    fn assert_supply(&self, supply: u128, fees: Amount) {
        for v in self.live() {
            let m = v.metrics();
            assert_eq!((m.total, m.genesis_supply), (supply, supply), "validator {}", v.id());
            let collected: Amount = (0..N as AccountId).map(|i| m.balances[&(FEES + i)]).sum();
            assert_eq!(collected, fees, "validator {}", v.id());
        }
    }

    fn stop(mut self, clients: Vec<Client>) {
        for client in clients {
            client.shutdown();
        }
        for v in self.validators.drain(..).flatten() {
            v.shutdown();
        }
        self.watch.assert_clean();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + LONG;
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

fn receipt(client: &mut Client, op: Op, outcome: Outcome) -> u64 {
    let wanted = |n: &Notice| matches!(n, Notice::Receipt { op: o, outcome: got, .. } if *o == op && *got == outcome);
    match client.wait_for(LONG, wanted) {
        Some(Notice::Receipt { round, .. }) => round,
        _ => panic!("no final receipt {outcome:?} for {op:?}; final so far: {:?}", client.finals()),
    }
}

/// Measure the pad one piece of work costs the whole system: everything
/// spent between `before` and now, less what the same number of idle rounds
/// would have cost anyway.
struct Meter {
    pad: PadUsage,
    round: u64,
    started: Instant,
    idle_per_round: f64,
}

impl Meter {
    fn start(committee: &Committee, clients: &[&Client], idle_per_round: f64) -> Meter {
        Meter { pad: committee.pad(clients), round: committee.round(), started: Instant::now(), idle_per_round }
    }

    fn report(&self, what: &str, committee: &Committee, clients: &[&Client]) {
        let spent = committee.pad(clients) - self.pad;
        let rounds = committee.round() - self.round;
        let net = spent.total() as f64 - rounds as f64 * self.idle_per_round;
        println!(
            "PAD {what}: {} bytes in all ({} of masks, {} of encryption pad) over {rounds} rounds and {} ms; \
             an idle round costs {:.0} bytes, leaving about {net:.0} bytes for the work itself",
            spent.total(),
            spent.mask_bytes,
            spent.enc_bytes,
            self.started.elapsed().as_millis(),
            self.idle_per_round
        );
    }
}

#[test]
fn a_payment_settles_over_tcp_with_pads_on_disk() {
    let (payer_account, payee_account) = (100, 101);
    let committee = Committee::start("payment", &[(payer_account, 1000), (payee_account, 500)]);
    let mut payer = committee.client(payer_account);
    let mut payee = committee.client(payee_account);
    committee.wait_connected(&[&payer, &payee]);
    let idle = committee.idle_cost_per_round(&[&payer, &payee]);

    let payment = Op::Transfer { from: payer_account, to: payee_account, amount: 250, fee: FEE, nonce: 0 };
    let meter = Meter::start(&committee, &[&payer, &payee], idle);
    let asked = payer.pad_usage();
    payer.submit(payment);

    // f + 1 matching, MAC-authenticated notices at each end.
    let round = receipt(&mut payer, payment, Outcome::Applied);
    let credited = payee.wait_for(LONG, |n| matches!(n, Notice::Credit { op, .. } if *op == payment));
    assert_eq!(credited, Some(Notice::Credit { op: payment, round }));
    let latency = meter.started.elapsed();

    committee.wait_ledgers("the payment to reach every ledger", |b| b[&payer_account] == 1000 - 250 - FEE && b[&payee_account] == 750);
    committee.assert_supply(1500, FEE);
    meter.report("one payment", &committee, &[&payer, &payee]);
    let request = payer.pad_usage() - asked;
    println!(
        "PAD the payer's side of that payment: {} bytes ({} of masks, {} of encryption pad); final after {} ms",
        request.total(),
        request.mask_bytes,
        request.enc_bytes,
        latency.as_millis()
    );

    // A second payment, to see that nonces carry on over the same links.
    let second = Op::Transfer { from: payer_account, to: payee_account, amount: 1, fee: FEE, nonce: 1 };
    payer.submit(second);
    receipt(&mut payer, second, Outcome::Applied);
    committee.stop(vec![payer, payee]);
}

#[test]
fn a_bond_is_posted_contested_and_split_by_an_arbitrator_over_tcp() {
    let (custodian, customer, arbitrator) = (100, 101, 102);
    let committee = Committee::start("escrow", &[(custodian, 1000), (customer, 500), (arbitrator, 100)]);
    let mut c_custodian = committee.client(custodian);
    let mut c_customer = committee.client(customer);
    let mut c_arbitrator = committee.client(arbitrator);
    committee.wait_connected(&[&c_custodian, &c_customer, &c_arbitrator]);
    let idle = committee.idle_cost_per_round(&[&c_custodian, &c_customer, &c_arbitrator]);
    let meter = Meter::start(&committee, &[&c_custodian, &c_customer, &c_arbitrator], idle);

    // The custodian posts an indefinite bond in its customer's favour.
    let bond = EscrowId { depositor: custodian, nonce: 0 };
    let post =
        Op::OpenEscrow { from: custodian, beneficiary: customer, arbitrator, amount: 300, fee: FEE, expires_at_round: 0, nonce: 0 };
    c_custodian.submit(post);
    receipt(&mut c_custodian, post, Outcome::Applied);
    for client in [&mut c_customer, &mut c_arbitrator] {
        let opened = client.wait_for(LONG, |n| matches!(n, Notice::EscrowOpened { id, .. } if *id == bond));
        assert!(
            matches!(&opened, Some(Notice::EscrowOpened { escrow, .. }) if escrow.amount == 300 && escrow.expires_at_round == 0),
            "{opened:?}"
        );
    }
    wait_until("the bond to appear on every ledger", || committee.live().all(|v| v.metrics().escrows.len() == 1));
    committee.assert_supply(1600, FEE);

    // It cannot take the bond back.
    let grab = Op::RefundEscrow { from: custodian, escrow_id: bond, fee: FEE, nonce: 1 };
    c_custodian.submit(grab);
    receipt(&mut c_custodian, grab, Outcome::Rejected(Reason::NotExpired));

    // The arbitrator awards 120 of the 300 to the customer.
    let ruling = Op::ResolveEscrow { from: arbitrator, escrow_id: bond, beneficiary_amount: 120, fee: FEE, nonce: 0 };
    c_arbitrator.submit(ruling);
    let round = receipt(&mut c_arbitrator, ruling, Outcome::Applied);
    let closed = Notice::EscrowClosed { id: bond, to_beneficiary: 120, to_depositor: 180, by: arbitrator, round };
    for client in [&mut c_custodian, &mut c_customer] {
        assert_eq!(client.wait_for(LONG, |n| matches!(n, Notice::EscrowClosed { .. })), Some(closed.clone()));
    }

    committee.wait_ledgers("the ruling to reach every ledger", |b| {
        b[&custodian] == 1000 - 300 - 2 * FEE + 180 && b[&customer] == 620 && b[&arbitrator] == 100 - FEE
    });
    wait_until("the bond to leave every ledger", || committee.live().all(|v| v.metrics().escrows.is_empty()));
    committee.assert_supply(1600, 3 * FEE);
    meter.report("one bond: opened, a refused refund, and a ruling", &committee, &[&c_custodian, &c_customer, &c_arbitrator]);
    committee.stop(vec![c_custodian, c_customer, c_arbitrator]);
}

#[test]
fn payments_continue_through_severed_links_and_a_validator_restart() {
    let (payer_account, payee_account) = (100, 101);
    let mut committee = Committee::start("faults", &[(payer_account, 1000), (payee_account, 500)]);
    let mut payer = committee.client(payer_account);
    let payee = committee.client(payee_account);
    committee.wait_connected(&[&payer, &payee]);
    let pay = |nonce: u64| Op::Transfer { from: payer_account, to: payee_account, amount: 10, fee: FEE, nonce };

    payer.submit(pay(0));
    receipt(&mut payer, pay(0), Outcome::Applied);

    // 1. Every TCP connection of validator 1 is cut while a payment is in
    //    flight. Its links reconnect, shake hands again and resend what was
    //    not acknowledged.
    let before: u64 = committee.validators[1].as_ref().unwrap().link_stats().iter().map(|(_, s)| s.connections).sum();
    payer.submit(pay(1));
    committee.validators[1].as_ref().unwrap().sever_links();
    receipt(&mut payer, pay(1), Outcome::Applied);
    wait_until("validator 1 to reconnect", || {
        let v = committee.validators[1].as_ref().unwrap();
        v.connected_peers() == N - 1 && v.link_stats().iter().map(|(_, s)| s.connections).sum::<u64>() >= before + (N as u64 - 1)
    });

    // 2. Validator 3 is stopped. Three validators are a quorum; rounds it
    //    should have led time out and are skipped.
    let addr = committee.addrs[3];
    committee.validators[3].take().unwrap().shutdown();
    payer.submit(pay(2));
    receipt(&mut payer, pay(2), Outcome::Applied);

    // 3. It starts again from its pads and persisted state on disk. Its
    //    channels resume beyond everything used before, every link is
    //    re-established, and it catches up to the committee via checkpoints.
    let listener = TcpListener::bind(addr).unwrap();
    committee.validators[3] = Some(committee.spawn_validator(3, listener));
    wait_until("validator 3 to reconnect to its peers", || committee.validators[3].as_ref().unwrap().connected_peers() == N - 1);
    payer.submit(pay(3));
    receipt(&mut payer, pay(3), Outcome::Applied);

    // ALL four validators — including the restarted one — must converge to the
    // exact same ledger state, height and conserved supply.
    committee.wait_ledgers("the payments to reach all four ledgers, including restarted validator 3", |b| {
        b[&payer_account] == 1000 - 4 * (10 + FEE) && b[&payee_account] == 540
    });
    committee.assert_supply(1500, 4 * FEE);

    // 4. Prove validator 3 is back as a full consensus participant: stop
    //    validator 2, so a quorum of three now *requires* validator 3!
    committee.validators[2].take().unwrap().shutdown();
    payer.submit(pay(4));
    receipt(&mut payer, pay(4), Outcome::Applied);
    committee.wait_ledgers("validator 3 to help finalize a payment after validator 2 stops", |b| {
        b[&payer_account] == 1000 - 5 * (10 + FEE) && b[&payee_account] == 550
    });
    committee.assert_supply(1500, 5 * FEE);

    let resent: u64 = committee.live().flat_map(|v| v.link_stats()).map(|(_, s)| s.resent).sum();
    println!("FAULTS {} messages were sent again after reconnecting; no mask or pad byte was used twice", resent);
    // `stop` checks the record of every frame sealed by anyone, including
    // both lives of validator 3.
    committee.stop(vec![payer, payee]);
}

#[test]
fn crashed_validator_catches_up_with_escrows_and_full_committee_restarts_from_disk() {
    let (depositor, beneficiary, arbitrator) = (100, 101, 102);
    let mut committee = Committee::start("catchup-restart", &[(depositor, 1000), (beneficiary, 500), (arbitrator, 100)]);
    let mut c_dep = committee.client(depositor);
    let c_ben = committee.client(beneficiary);
    let mut c_arb = committee.client(arbitrator);
    committee.wait_connected(&[&c_dep, &c_ben, &c_arb]);

    // 1. Open an indefinite bond while all four validators are up.
    let bond = EscrowId { depositor, nonce: 0 };
    let open = Op::OpenEscrow { from: depositor, beneficiary, arbitrator, amount: 300, fee: FEE, expires_at_round: 0, nonce: 0 };
    c_dep.submit(open);
    receipt(&mut c_dep, open, Outcome::Applied);
    wait_until("bond on all four ledgers", || committee.live().all(|v| v.metrics().escrows.len() == 1));

    // 2. Stop validator 3 and simulate a crash (dirty fence ahead of its round,
    //    forcing it through the crash-muted + checkpoint catch-up path).
    let addr3 = committee.addrs[3];
    let round_before_crash = committee.validators[3].as_ref().unwrap().metrics().round;
    committee.validators[3].take().unwrap().shutdown();
    {
        let state_dir = itl_node::deploy::validator_state_dir(&committee.root, 3);
        let (mut store, _, _, _) = itl_node::state::StateStore::open(&state_dir).unwrap();
        // Force a crash-style write-ahead fence (`clean = 0`) past its last round.
        store.ensure_fence(round_before_crash + 8).unwrap();
    }

    // 3. While validator 3 is down, open a second escrow, make a payment, and
    //    let the remaining three validators cross at least one checkpoint boundary.
    let pay1 = Op::Transfer { from: depositor, to: beneficiary, amount: 50, fee: FEE, nonce: 1 };
    c_dep.submit(pay1);
    receipt(&mut c_dep, pay1, Outcome::Applied);
    let bond2 = EscrowId { depositor, nonce: 2 };
    let open2 = Op::OpenEscrow { from: depositor, beneficiary, arbitrator, amount: 100, fee: FEE, expires_at_round: 0, nonce: 2 };
    c_dep.submit(open2);
    receipt(&mut c_dep, open2, Outcome::Applied);
    wait_until("live committee to produce a checkpoint past the crash", || {
        committee.live().all(|v| v.metrics().checkpoint_round > round_before_crash + 8)
    });

    // 4. Restart crashed validator 3: it must catch up via fingerprint-verified
    //    checkpoint to the exact balances and both open escrows.
    let listener3 = TcpListener::bind(addr3).unwrap();
    committee.validators[3] = Some(committee.spawn_validator(3, listener3));
    committee.wait_ledgers("crashed validator 3 to catch up to balances", |b| {
        b[&depositor] == 1000 - 300 - 50 - 100 - 3 * FEE && b[&beneficiary] == 550
    });
    wait_until("crashed validator 3 to catch up to both open escrows", || {
        committee.live().all(|v| v.metrics().escrows.len() == 2)
    });
    committee.assert_supply(1600, 3 * FEE);

    // 5. Full-committee clean shutdown and restart from disk!
    for slot in &mut committee.validators {
        if let Some(v) = slot.take() {
            v.shutdown();
        }
    }
    for i in 0..N {
        let listener = TcpListener::bind(committee.addrs[i]).unwrap();
        committee.validators[i] = Some(committee.spawn_validator(i as u32, listener));
    }
    committee.wait_connected(&[&c_dep, &c_ben, &c_arb]);

    // Immediately after restart, persisted balances and escrows are intact,
    // and the restarted committee settles a ruling on bond2 cleanly!
    let ruling = Op::ResolveEscrow { from: arbitrator, escrow_id: bond2, beneficiary_amount: 60, fee: FEE, nonce: 0 };
    c_arb.submit(ruling);
    receipt(&mut c_arb, ruling, Outcome::Applied);
    committee.wait_ledgers("full restarted committee to settle the ruling", |b| {
        b[&depositor] == 1000 - 300 - 50 - 100 + 40 - 3 * FEE && b[&beneficiary] == 610 && b[&arbitrator] == 100 - FEE
    });
    wait_until("only the first bond remains open on all four ledgers", || {
        committee.live().all(|v| {
            let e = v.metrics().escrows;
            e.len() == 1 && e[0].0 == bond
        })
    });
    committee.assert_supply(1600, 4 * FEE);
    committee.stop(vec![c_dep, c_ben, c_arb]);
}
