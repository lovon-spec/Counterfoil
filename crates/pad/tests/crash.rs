//! Crash consistency of the pad store.
//!
//! `power_loss_fuzz` drives two endpoints through random traffic, replays,
//! injections, restarts and power losses in which any subset of unsynced
//! writes is lost, and checks after every step that no mask or pad byte is
//! ever used twice, no frame is accepted twice, and traffic flows again
//! once the ends have exchanged hellos.
//!
//! `kill_nine_never_reuses_pad` does the same for real files and a real
//! process killed with SIGKILL at random moments.

mod common;

use common::{frame_info, relationship, Side};
use itl_pad::channel::{Channel, ChannelConfig, ChannelError, Incoming};
use itl_pad::pad::{PadConfig, TxPad};
use itl_pad::provision::{generate, open_files, write_files, Geometry, Role};
use itl_pad::store::{Fuse, MemStore};
use itl_pad::PadError;
use itl_testkit::TestRng;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::process::{Command, Stdio};

/// A frame as sent, with its message type and body unless it is a hello.
type Sent = (Vec<u8>, Option<(u8, Vec<u8>)>);

/// Everything one endpoint has ever put on the wire, checked for reuse.
#[derive(Default)]
struct WireLog {
    frames: Vec<Sent>,
    last_seq: Option<u64>,
    enc_high_water: u64,
}

impl WireLog {
    /// Record a frame and assert it reuses nothing sent before it.
    fn record(&mut self, frame: Vec<u8>, content: Option<(u8, Vec<u8>)>) -> usize {
        let info = frame_info(&frame);
        assert!(self.last_seq.is_none_or(|s| info.seq > s), "mask {} reused or out of order", info.seq);
        self.last_seq = Some(info.seq);
        if info.encrypted {
            assert!(info.enc_offset >= self.enc_high_water, "pad bytes at {} reused", info.enc_offset);
            self.enc_high_water = info.enc_offset + info.body_len;
        }
        self.frames.push((frame, content));
        self.frames.len() - 1
    }
}

struct World {
    sides: [Side; 2],
    channels: [Option<Channel<MemStore>>; 2],
    logs: [WireLog; 2],
    /// Frames accepted so far, as (sender, index into its log).
    accepted: BTreeSet<(usize, usize)>,
    /// `stale[x]`: endpoint `x` may be sending below its peer's receive floor,
    /// because the peer restarted and `x` has not yet processed its hello.
    stale: [bool; 2],
    pad: PadConfig,
    fuses: [Fuse; 2],
    masks: u64,
}

impl World {
    fn channel(&mut self, x: usize) -> &mut Channel<MemStore> {
        self.channels[x].as_mut().expect("channel is open")
    }

    fn restart(&mut self, x: usize) {
        self.channels[x] = None;
        self.channels[x] = Some(self.sides[x].open(self.pad, ChannelConfig::default()));
        // The restarted end resumes sending beyond its peer's ceiling, so it
        // is in step again. Its own receive floor jumped, which the peer
        // does not know yet.
        self.stale[x] = false;
        self.stale[1 - x] = true;
        // Opening must leave nothing below the resume points on the medium.
        let (tx, rx) = (self.channel(x).tx_inventory(), self.channel(x).rx_inventory());
        self.sides[x].assert_masks_erased_durably(self.masks - tx.masks_left, self.masks - rx.masks_left);
    }

    /// The process of endpoint `x` dies; any subset of its unsynced writes
    /// is lost.
    fn power_loss(&mut self, x: usize, rng: &mut TestRng) {
        self.channels[x] = None;
        self.sides[x].crash(rng);
        self.fuses[x].disarm();
        self.restart(x);
    }

    /// Deliver frame `index` of sender `x` to the other end.
    fn deliver(&mut self, x: usize, index: usize, newest: bool) {
        let (frame, content) = self.logs[x].frames[index].clone();
        let result = self.channel(1 - x).open(&frame);
        match result {
            Ok(incoming) => {
                assert!(self.accepted.insert((x, index)), "frame accepted twice");
                match (incoming, content) {
                    (Incoming::Data { msg_type, body, .. }, Some((t, b))) => assert_eq!((msg_type, body), (t, b)),
                    (Incoming::Hello, None) => self.stale[1 - x] = false,
                    (got, sent) => panic!("delivered {got:?} but sent {sent:?}"),
                }
            }
            Err(ChannelError::Replay) => {
                assert!(
                    !newest || self.stale[x] || self.accepted.contains(&(x, index)),
                    "the newest frame of a synchronized sender was rejected as a replay"
                );
            }
            // A stale sender that learns the peer's floor may find its pad
            // used up, and a hello can then fail to apply.
            Err(ChannelError::Pad(PadError::Exhausted)) => {}
            // The receiver's power was cut partway through; the caller restarts it.
            Err(ChannelError::Pad(PadError::Io(_))) if self.fuses[1 - x].is_blown() => {}
            Err(e) => panic!("genuine frame rejected: {e:?}"),
        }
    }

    /// Returns false when the sender's pad is exhausted.
    fn send(&mut self, x: usize, rng: &mut TestRng, deliver: bool) -> bool {
        let len = rng.below(64) as usize;
        let body = rng.bytes(len);
        let msg_type = 1 + rng.below(200) as u8;
        let encrypt = rng.chance(2, 3);
        match self.channel(x).seal(msg_type, &body, encrypt) {
            Ok(frame) => {
                let index = self.logs[x].record(frame, Some((msg_type, body)));
                if deliver {
                    self.deliver(x, index, true);
                }
                true
            }
            Err(ChannelError::Pad(PadError::Exhausted)) => false,
            Err(ChannelError::Pad(PadError::Io(_))) if self.fuses[x].is_blown() => false,
            Err(e) => panic!("seal failed: {e:?}"),
        }
    }

    fn hello(&mut self, x: usize) {
        match self.channel(x).hello() {
            Ok(frame) => {
                let index = self.logs[x].record(frame, None);
                self.deliver(x, index, true);
            }
            Err(ChannelError::Pad(PadError::Exhausted)) => {}
            Err(ChannelError::Pad(PadError::Io(_))) if self.fuses[x].is_blown() => {}
            Err(e) => panic!("hello failed: {e:?}"),
        }
    }
}

#[test]
fn power_loss_fuzz() {
    let mut total_frames = 0usize;
    let mut total_crashes = 0usize;
    let mut mid_operation_crashes = 0usize;
    let mut exhausted_runs = 0usize;
    for seed in 0..150u64 {
        let mut rng = TestRng::new(9000 + seed);
        // Every sixth run has a pad small enough to run out.
        let masks = if seed % 6 == 0 { 300 } else { 6000 };
        let geometry = Geometry { keys: 2, masks, enc_bytes: 256 * 1024 };
        let pad = PadConfig { seq_chunk: rng.range(1, 16), enc_chunk: rng.range(0, 512) };
        let (a, b) = relationship(seed, geometry);
        let channels = [
            Some(a.open(pad, ChannelConfig::default())),
            Some(b.open(pad, ChannelConfig::default())),
        ];
        let mut w = World {
            sides: [a, b],
            channels,
            logs: [WireLog::default(), WireLog::default()],
            accepted: BTreeSet::new(),
            stale: [false, false],
            pad,
            fuses: [Fuse::default(), Fuse::default()],
            masks,
        };
        for x in 0..2 {
            w.sides[x].attach_fuse(&w.fuses[x]);
        }

        for _ in 0..300 {
            let x = rng.below(2) as usize;
            match rng.below(13) {
                0..=5 => {
                    let deliver = rng.chance(4, 5);
                    w.send(x, &mut rng, deliver);
                }
                6 => {
                    // Replay or late delivery of an old frame.
                    if !w.logs[x].frames.is_empty() {
                        let index = rng.below(w.logs[x].frames.len() as u64) as usize;
                        w.deliver(x, index, false);
                    }
                }
                7 => {
                    // Injection: a corrupted copy of a genuine frame.
                    if !w.logs[x].frames.is_empty() {
                        let index = rng.below(w.logs[x].frames.len() as u64) as usize;
                        let mut forged = w.logs[x].frames[index].0.clone();
                        let bit = rng.below(forged.len() as u64 * 8) as usize;
                        forged[bit / 8] ^= 1 << (bit % 8);
                        assert!(w.channel(1 - x).open(&forged).is_err(), "forgery accepted");
                    }
                }
                8 => {
                    // Power loss: an arbitrary subset of unsynced writes survives.
                    w.power_loss(x, &mut rng);
                    total_crashes += 1;
                }
                10 => {
                    // Power loss partway through an operation: after a few
                    // more writes or syncs, everything endpoint x does fails.
                    w.fuses[x].arm(rng.below(8));
                    match rng.below(3) {
                        0 => {
                            w.send(x, &mut rng, true);
                        }
                        1 => w.hello(x),
                        _ => {
                            if !w.logs[1 - x].frames.is_empty() {
                                let index = w.logs[1 - x].frames.len() - 1;
                                w.deliver(1 - x, index, false);
                            }
                        }
                    }
                    if w.fuses[x].is_blown() {
                        w.power_loss(x, &mut rng);
                        mid_operation_crashes += 1;
                    } else {
                        w.fuses[x].disarm();
                    }
                }
                9 => w.restart(x), // process restart, nothing lost
                _ => {
                    w.hello(x);
                    w.hello(1 - x);
                }
            }
        }

        // After a hello in each direction, traffic must flow both ways.
        w.hello(0);
        w.hello(1);
        let exhausted = (0..2).any(|x| w.channel(x).tx_inventory().masks_left < 4);
        exhausted_runs += exhausted as usize;
        for x in 0..2 {
            if exhausted {
                break;
            }
            assert!(!w.stale[x], "seed {seed}: endpoint {x} is still out of step after the hellos");
            let before = w.accepted.len();
            if w.send(x, &mut rng, true) {
                assert_eq!(w.accepted.len(), before + 1, "seed {seed}: endpoint {x} cannot get a frame through");
            }
        }
        total_frames += w.logs[0].frames.len() + w.logs[1].frames.len();
    }
    assert!(
        total_frames > 12_000 && total_crashes > 2_000 && mid_operation_crashes > 500 && exhausted_runs > 5,
        "{total_frames} frames, {total_crashes} crashes, {mid_operation_crashes} mid-operation, {exhausted_runs} exhausted"
    );
}

// ---------------------------------------------------------------------------
// Real files, real SIGKILL
// ---------------------------------------------------------------------------

const WORKER_ENV: &str = "ITL_PAD_KILL9_DIR";

/// Not a test in its own right. When the kill-9 test re-executes this binary
/// with `WORKER_ENV` set, this consumes pad as fast as it can and reports
/// every grant on stdout until it is killed.
#[test]
fn kill9_worker() {
    let Ok(dir) = std::env::var(WORKER_ENV) else { return };
    let stores = open_files(std::path::Path::new(&dir), Role::Sender).unwrap();
    let mut tx = TxPad::open(stores, PadConfig { seq_chunk: 32, enc_chunk: 2048 }).unwrap();
    let mut out = std::io::stdout().lock();
    let mut len = 1u64;
    loop {
        len = len * 37 % 101;
        let grant = match tx.take(len) {
            Ok(g) => g,
            Err(PadError::Exhausted) => break,
            Err(e) => panic!("{e:?}"),
        };
        // An all-zero mask would mean an erased slot was handed out again.
        let erased = grant.mask.iter().all(|&b| b == 0);
        writeln!(out, "USE {} {} {} {}", grant.seq, grant.enc_offset, len, erased as u8).unwrap();
        out.flush().unwrap();
    }
}

#[test]
fn kill_nine_never_reuses_pad() {
    if std::env::var(WORKER_ENV).is_ok() {
        return;
    }
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("kill9-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = TestRng::new(4242);
    let geometry = Geometry { keys: 1, masks: 60_000, enc_bytes: 4 * 1024 * 1024 };
    write_files(&dir, &generate(&mut rng, geometry).unwrap(), Role::Sender).unwrap();

    let mut last_seq: Option<u64> = None;
    let mut enc_high_water = 0u64;
    let mut grants = 0u64;
    let mut productive_runs = 0;
    // Under load a child may be killed before it gets going, so keep trying
    // until enough runs have made progress.
    for attempt in 0..200 {
        if attempt >= 25 && productive_runs >= 5 && grants > 100 {
            break;
        }
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "kill9_worker", "--nocapture", "--test-threads", "1"])
            .env(WORKER_ENV, &dir)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        std::thread::sleep(std::time::Duration::from_millis(rng.range(30, 160)));
        child.kill().unwrap(); // SIGKILL
        let mut output = String::new();
        child.stdout.take().unwrap().read_to_string(&mut output).unwrap();
        child.wait().unwrap();

        let mut lines: Vec<&str> = output.lines().filter(|l| l.starts_with("USE ")).collect();
        if !output.ends_with('\n') {
            lines.pop(); // the kill may have cut the last line short
        }
        if !lines.is_empty() {
            productive_runs += 1;
        }
        for line in lines {
            let fields: Vec<u64> = line[4..].split(' ').map(|f| f.parse().unwrap()).collect();
            let (seq, offset, len, erased) = (fields[0], fields[1], fields[2], fields[3]);
            assert_eq!(erased, 0, "an erased mask was handed out at seq {seq}");
            assert!(last_seq.is_none_or(|s| seq > s), "mask {seq} handed out twice");
            assert!(offset >= enc_high_water, "pad bytes at {offset} handed out twice");
            last_seq = Some(seq);
            enc_high_water = offset + len;
            grants += 1;
        }
    }
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(productive_runs >= 5 && grants > 100, "{productive_runs} productive runs, {grants} grants");
}
