//! The reliable link on its own: two parties, real TCP, pads on disk.
//! Messages must arrive in order and exactly once however often the
//! connection is cut, and a party that restarts must be able to carry on.

use itl_node::deploy::{open_channel, provision, validator_peer_dir, Sizes};
use itl_node::link::{serve, Link, Role};
use itl_pad::provision::Geometry;
use itl_testkit::TestRng;
use std::collections::BTreeMap;
use std::net::{SocketAddr, TcpListener};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Inbox = Arc<Mutex<Vec<u32>>>;

struct Pair {
    root: PathBuf,
    addr: SocketAddr,
    stop: Arc<AtomicBool>,
    acceptor: Option<JoinHandle<()>>,
}

fn collect(inbox: &Inbox) -> itl_node::link::Deliver {
    let inbox = inbox.clone();
    Box::new(move |_, payload: Vec<u8>, encrypted| {
        assert!(encrypted);
        inbox.lock().unwrap().push(u32::from_le_bytes(payload[..4].try_into().unwrap()));
    })
}

impl Pair {
    fn provision(name: &str) -> Pair {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let geometry = Geometry { keys: 2, masks: 60_000, enc_bytes: 1 << 20 };
        provision(&root, 2, &[], &Sizes { validator: geometry, client: geometry }, &mut TestRng::new(9)).unwrap();
        Pair { root, addr: "127.0.0.1:0".parse().unwrap(), stop: Arc::new(AtomicBool::new(false)), acceptor: None }
    }

    /// Party 0 dials.
    fn dialer(&self, inbox: &Inbox) -> Arc<Link> {
        let channel = open_channel(&validator_peer_dir(&self.root, 0, 1), 0, 1).unwrap();
        Link::spawn(0, 1, channel, Role::Dial(self.addr), collect(inbox), None)
    }

    /// Party 1 listens. Binds the address on first use and keeps it after.
    fn acceptor(&mut self, inbox: &Inbox) -> Arc<Link> {
        self.stop_serving();
        let listener = TcpListener::bind(self.addr).unwrap();
        self.addr = listener.local_addr().unwrap();
        let channel = open_channel(&validator_peer_dir(&self.root, 1, 0), 1, 0).unwrap();
        let link = Link::spawn(1, 0, channel, Role::Accept, collect(inbox), None);
        let (links, stop) = (BTreeMap::from([(0u32, link.clone())]), Arc::new(AtomicBool::new(false)));
        self.stop = stop.clone();
        self.acceptor = Some(std::thread::spawn(move || serve(listener, links, stop)));
        link
    }

    fn stop_serving(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(t) = self.acceptor.take() {
            t.join().unwrap();
        }
    }
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(40);
    while !done() {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn send(link: &Link, range: std::ops::Range<u32>) {
    for i in range {
        link.send(7, i.to_le_bytes().to_vec(), true);
    }
}

#[test]
fn messages_arrive_once_and_in_order_however_often_the_connection_is_cut() {
    let mut pair = Pair::provision("link-cuts");
    let (at_a, at_b): (Inbox, Inbox) = Default::default();
    let b = pair.acceptor(&at_b);
    let a = pair.dialer(&at_a);

    // Messages queued before any connection exists are delivered once it does.
    send(&a, 0..50);
    send(&b, 0..50);
    wait_until("the first messages", || at_b.lock().unwrap().len() == 50 && at_a.lock().unwrap().len() == 50);

    // Keep cutting the connection while both sides send, until some
    // message had to be sent a second time.
    let mut next = 50;
    let mut cuts = 0;
    while a.stats().resent + b.stats().resent == 0 || cuts < 5 {
        send(&a, next..next + 400);
        send(&b, next..next + 400);
        // Cut once the new messages have started to arrive, so that some
        // are on the wire at that moment.
        wait_until("traffic to flow", || at_b.lock().unwrap().len() as u32 > next + 20 && at_a.lock().unwrap().len() as u32 > next + 20);
        next += 400;
        if cuts % 2 == 0 {
            a.sever()
        } else {
            b.sever()
        }
        cuts += 1;
        assert!(cuts < 200, "no retransmission was ever needed");
    }
    wait_until("everything to arrive", || at_b.lock().unwrap().len() as u32 == next && at_a.lock().unwrap().len() as u32 == next);
    std::thread::sleep(Duration::from_millis(100));

    let expected: Vec<u32> = (0..next).collect();
    assert_eq!(*at_b.lock().unwrap(), expected, "A to B: out of order, lost or duplicated");
    assert_eq!(*at_a.lock().unwrap(), expected, "B to A: out of order, lost or duplicated");
    let (sa, sb) = (a.stats(), b.stats());
    assert!(sa.connections > 3 && sa.resent + sb.resent > 0);
    // Acknowledged messages are not kept, and were not sent again: far fewer
    // were resent than were sent.
    wait_until("the last acknowledgements", || a.backlog() == 0 && b.backlog() == 0);
    assert!(sa.resent + sb.resent < 2 * next as u64 / 3, "{} + {} resent of {next}", sa.resent, sb.resent);
    println!(
        "LINK {cuts} cuts, {} connections; {} of {} messages sent twice, {} duplicates dropped on arrival",
        sa.connections,
        sa.resent + sb.resent,
        2 * next,
        sa.duplicates + sb.duplicates
    );
    a.shutdown();
    b.shutdown();
    pair.stop_serving();
    let _ = std::fs::remove_dir_all(&pair.root);
}

#[test]
fn a_restarted_party_takes_up_the_link_again() {
    let mut pair = Pair::provision("link-restart");
    let (at_a, at_b): (Inbox, Inbox) = Default::default();
    let b = pair.acceptor(&at_b);
    let a = pair.dialer(&at_a);
    send(&a, 0..100);
    send(&b, 0..100);
    wait_until("the first exchange", || at_b.lock().unwrap().len() == 100 && at_a.lock().unwrap().len() == 100);
    wait_until("acknowledgements", || a.backlog() == 0 && b.backlog() == 0);
    let used_before = b.pad_inventory();

    // B stops. A keeps sending into the void; its messages wait.
    b.shutdown();
    pair.stop_serving();
    // The pad files are locked while a link holds them open.
    drop(b);
    send(&a, 100..300);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(a.backlog(), 200);

    // B comes back from its pads on disk, with no memory of the link's
    // numbering. It receives what A held for it, and can send again.
    let at_b2: Inbox = Default::default();
    let b2 = pair.acceptor(&at_b2);
    send(&b2, 1000..1100);
    wait_until("the held messages", || at_b2.lock().unwrap().len() == 200);
    assert_eq!(*at_b2.lock().unwrap(), (100..300).collect::<Vec<u32>>());
    wait_until("the restarted party's messages", || at_a.lock().unwrap().len() == 200);
    assert_eq!(at_a.lock().unwrap()[100..], (1000..1100).collect::<Vec<u32>>());
    wait_until("acknowledgements", || a.backlog() == 0 && b2.backlog() == 0);

    // Its pad resumed beyond everything the first life used.
    assert!(b2.pad_inventory().masks_left < used_before.masks_left);
    assert!(b2.pad_inventory().enc_bytes_left < used_before.enc_bytes_left);
    a.shutdown();
    b2.shutdown();
    pair.stop_serving();
    let _ = std::fs::remove_dir_all(&pair.root);
}
