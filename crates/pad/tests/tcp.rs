//! The channel over real TCP connections with pads in real files: session
//! establishment, traffic in both directions, recovery after one end
//! restarts, and an intruder who connects and injects frames.

use itl_pad::channel::{Channel, ChannelConfig};
use itl_pad::pad::{PadConfig, RxPad, TxPad};
use itl_pad::provision::{generate, open_files, write_files, Geometry, Role};
use itl_pad::store::FileStore;
use itl_pad::transport::{Message, Session, SessionError};
use itl_testkit::TestRng;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::thread;

const PAD: PadConfig = PadConfig { seq_chunk: 16, enc_chunk: 4096 };

fn open_channel(dir: &Path, local: u32, peer: u32) -> Channel<FileStore> {
    let tx = TxPad::open(open_files(dir, Role::Sender).unwrap(), PAD).unwrap();
    let rx = RxPad::open(open_files(dir, Role::Receiver).unwrap(), PAD).unwrap();
    Channel::new(local, peer, tx, rx, ChannelConfig::default())
}

fn provision(name: &str, seed: u64) -> (PathBuf, PathBuf) {
    let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let (a, b) = (root.join("a"), root.join("b"));
    std::fs::create_dir_all(&a).unwrap();
    std::fs::create_dir_all(&b).unwrap();
    let mut rng = TestRng::new(seed);
    let geometry = Geometry { keys: 2, masks: 4000, enc_bytes: 512 * 1024 };
    let (a_to_b, b_to_a) = (generate(&mut rng, geometry).unwrap(), generate(&mut rng, geometry).unwrap());
    write_files(&a, &a_to_b, Role::Sender).unwrap();
    write_files(&a, &b_to_a, Role::Receiver).unwrap();
    write_files(&b, &b_to_a, Role::Sender).unwrap();
    write_files(&b, &a_to_b, Role::Receiver).unwrap();
    (a, b)
}

/// Serve one connection: answer `count` messages with their bodies reversed.
fn echo_server(listener: &TcpListener, channel: Channel<FileStore>, count: usize) -> Channel<FileStore> {
    let (stream, _) = listener.accept().unwrap();
    let mut session = Session::establish(channel, stream).map_err(|(_, e)| e).unwrap();
    for _ in 0..count {
        let Message { msg_type, mut body, encrypted } = session.recv().unwrap();
        body.reverse();
        session.send(msg_type, &body, encrypted).unwrap();
    }
    session.into_channel()
}

fn exchange(session: &mut Session<FileStore, TcpStream>, rng: &mut TestRng, count: usize) {
    for i in 0..count {
        let len = rng.below(300) as usize;
        let body = rng.bytes(len);
        let encrypt = i % 3 != 0;
        session.send(1 + (i % 100) as u8, &body, encrypt).unwrap();
        let reply = session.recv().unwrap();
        let mut expected = body.clone();
        expected.reverse();
        assert_eq!(reply, Message { msg_type: 1 + (i % 100) as u8, body: expected, encrypted: encrypt });
    }
}

#[test]
fn sessions_over_tcp_survive_a_restart_and_an_intruder() {
    let (dir_a, dir_b) = provision("tcp", 77);
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let mut rng = TestRng::new(78);

    // 1. First connection.
    let channel_a = open_channel(&dir_a, 1, 2);
    let channel_b = open_channel(&dir_b, 2, 1);
    let (channel_a, listener) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            echo_server(&listener, channel_b, 40);
            listener
        });
        let mut session = Session::establish(channel_a, TcpStream::connect(addr).unwrap()).map_err(|(_, e)| e).unwrap();
        exchange(&mut session, &mut rng, 40);
        assert_eq!(session.dropped_frames(), 0);
        (session.into_channel(), server.join().unwrap())
    });

    // 2. B restarts from disk; A keeps running and reconnects. B has
    //    abandoned part of a reserved chunk, so A's opening hello is below
    //    B's floor and establishment relies on the answering hello.
    let channel_b = open_channel(&dir_b, 2, 1);
    let (channel_a, listener) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            echo_server(&listener, channel_b, 25);
            listener
        });
        let mut session = Session::establish(channel_a, TcpStream::connect(addr).unwrap()).map_err(|(_, e)| e).unwrap();
        exchange(&mut session, &mut rng, 25);
        (session.into_channel(), server.join().unwrap())
    });

    // 3. An intruder connects in A's place and sends well-framed garbage.
    //    B never becomes established and gets its channel back unharmed.
    let channel_b = open_channel(&dir_b, 2, 1);
    let before = channel_b.rx_inventory();
    let tx_before = channel_b.tx_inventory();
    let (channel_b, listener) = thread::scope(|scope| {
        let server = scope.spawn(|| {
            let (stream, _) = listener.accept().unwrap();
            let Err((channel, error)) = Session::establish(channel_b, stream) else {
                panic!("the intruder was accepted as the peer");
            };
            assert!(matches!(error, SessionError::Io(_)), "{error:?}");
            (channel, listener)
        });
        let mut intruder = TcpStream::connect(addr).unwrap();
        // Read B's hello first. Closing with it unread could reset the
        // connection before B has read what follows.
        let mut len = [0u8; 4];
        intruder.read_exact(&mut len).unwrap();
        let mut hello = vec![0u8; u32::from_le_bytes(len) as usize];
        intruder.read_exact(&mut hello).unwrap();
        for _ in 0..200 {
            let len = rng.range(52, 300) as usize;
            let mut frame = rng.bytes(len);
            frame[0] = 1; // version
            frame[1] &= 1; // flags
            frame[3] = 0; // reserved
            frame[4..8].copy_from_slice(&1u32.to_le_bytes()); // "from A"
            frame[8..12].copy_from_slice(&2u32.to_le_bytes()); // "to B"
            frame[12..16].copy_from_slice(&0u32.to_le_bytes());
            // A sequence number B has not seen yet, so the frame gets as far
            // as tag verification.
            frame[16..24].copy_from_slice(&rng.range(3000, 3999).to_le_bytes());
            let body_len = (len - 52) as u32;
            frame[32..36].copy_from_slice(&body_len.to_le_bytes());
            intruder.write_all(&(len as u32).to_le_bytes()).unwrap();
            intruder.write_all(&frame).unwrap();
        }
        intruder.shutdown(std::net::Shutdown::Write).unwrap();
        let result = server.join().unwrap();
        drop(intruder);
        result
    });
    assert_eq!(channel_b.rx_inventory(), before, "the intruder cost B no key material");
    assert!(channel_b.auth_failures() > 0);
    // B's opening hello is the only thing an unauthenticated peer can make
    // it spend, and it is spent once however many connections are opened.
    assert!(tx_before.masks_left - channel_b.tx_inventory().masks_left <= 1);

    // 4. The genuine peer reconnects and everything still works.
    thread::scope(|scope| {
        let server = scope.spawn(|| echo_server(&listener, channel_b, 25));
        let mut session = Session::establish(channel_a, TcpStream::connect(addr).unwrap()).map_err(|(_, e)| e).unwrap();
        exchange(&mut session, &mut rng, 25);
        server.join().unwrap();
    });

    std::fs::remove_dir_all(dir_a.parent().unwrap()).unwrap();
}

#[test]
fn a_fingerprint_key_is_stored_beside_the_pads_and_checked_on_load() {
    use itl_pad::provision::FingerprintKey;
    use itl_pad::PadError;
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("fpkey-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    let mut rng = TestRng::new(5);

    let key = FingerprintKey::generate(&mut rng).unwrap();
    key.write(&dir).unwrap();
    let loaded = FingerprintKey::read(&dir).unwrap();
    assert_eq!(loaded.element(), key.element());
    assert_ne!(FingerprintKey::generate(&mut rng).unwrap().element(), key.element());

    // An erased, truncated or missing key is refused.
    std::fs::write(dir.join("fp.key"), [0u8; 16]).unwrap();
    assert!(matches!(FingerprintKey::read(&dir), Err(PadError::Corrupt(_))));
    std::fs::write(dir.join("fp.key"), [7u8; 15]).unwrap();
    assert!(matches!(FingerprintKey::read(&dir), Err(PadError::Corrupt(_))));
    std::fs::write(dir.join("fp.key"), [0xffu8; 16]).unwrap();
    assert!(matches!(FingerprintKey::read(&dir), Err(PadError::Corrupt(_))), "not a canonical field element");
    std::fs::remove_file(dir.join("fp.key")).unwrap();
    assert!(matches!(FingerprintKey::read(&dir), Err(PadError::Io(_))));
    std::fs::remove_dir_all(&dir).unwrap();
}
