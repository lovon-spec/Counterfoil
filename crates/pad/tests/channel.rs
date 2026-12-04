//! Channel behaviour: confidentiality on the wire, rejection of tampering,
//! replay, reordering and injection, exhaustion, erasure, restart
//! resynchronization and key rotation.

mod common;

use common::{frame_info, relationship, Side};
use itl_pad::channel::{pad_cost, Channel, ChannelConfig, ChannelError, Incoming, HEADER_LEN, MSG_HELLO, TAG_LEN};
use itl_pad::pad::{Inventory, PadConfig};
use itl_pad::provision::Geometry;
use itl_pad::store::{BlockStore, MemStore};
use itl_pad::PadError;
use itl_testkit::TestRng;

const GEOMETRY: Geometry = Geometry { keys: 4, masks: 2000, enc_bytes: 64 * 1024 };
const PAD: PadConfig = PadConfig { seq_chunk: 8, enc_chunk: 256 };

fn open_pair(seed: u64) -> (Side, Side, Channel<MemStore>, Channel<MemStore>) {
    let (a, b) = relationship(seed, GEOMETRY);
    let (ca, cb) = (a.open(PAD, ChannelConfig::default()), b.open(PAD, ChannelConfig::default()));
    (a, b, ca, cb)
}

fn data(msg_type: u8, body: &[u8], encrypted: bool) -> Incoming {
    Incoming::Data { msg_type, body: body.to_vec(), encrypted }
}

#[test]
fn round_trip_in_both_directions_and_both_modes() {
    let (_a, _b, mut ca, mut cb) = open_pair(1);
    let f1 = ca.seal(7, b"pay 10 to carol", true).unwrap();
    let f2 = ca.seal(8, b"public vote", false).unwrap();
    let f3 = cb.seal(9, b"receipt", true).unwrap();
    let f4 = ca.seal(7, b"", true).unwrap();
    assert_eq!(cb.open(&f1).unwrap(), data(7, b"pay 10 to carol", true));
    assert_eq!(cb.open(&f2).unwrap(), data(8, b"public vote", false));
    assert_eq!(ca.open(&f3).unwrap(), data(9, b"receipt", true));
    assert_eq!(cb.open(&f4).unwrap(), data(7, b"", true));
    assert_eq!(ca.auth_failures() + cb.auth_failures(), 0);
}

#[test]
fn the_wire_carries_ciphertext_and_pad_cost_is_exactly_as_documented() {
    let (_a, _b, mut ca, mut cb) = open_pair(2);
    let body = b"a confidential amount: 1234567890";
    let before = ca.tx_inventory();

    let encrypted = ca.seal(1, body, true).unwrap();
    assert_eq!(encrypted.len(), HEADER_LEN + body.len() + TAG_LEN);
    let wire_body = &encrypted[HEADER_LEN..HEADER_LEN + body.len()];
    assert_ne!(wire_body, body);
    // No window of the plaintext survives on the wire.
    assert!(!encrypted.windows(8).any(|w| body.windows(8).any(|p| p == w)));
    let cost = pad_cost(body.len(), true);
    let after = ca.tx_inventory();
    assert_eq!(before.masks_left - after.masks_left, cost.mask_bytes / 16);
    assert_eq!(before.enc_bytes_left - after.enc_bytes_left, cost.enc_bytes);

    let plain = ca.seal(1, body, false).unwrap();
    assert_eq!(&plain[HEADER_LEN..HEADER_LEN + body.len()], body);
    let last = ca.tx_inventory();
    assert_eq!(after.masks_left - last.masks_left, 1);
    assert_eq!(after.enc_bytes_left, last.enc_bytes_left, "an unencrypted frame uses no encryption pad");

    // Two encryptions of the same body differ, and their pads do not overlap.
    let again = ca.seal(1, body, true).unwrap();
    assert_ne!(&again[HEADER_LEN..HEADER_LEN + body.len()], wire_body);
    let (i1, i2) = (frame_info(&encrypted), frame_info(&again));
    assert!(i2.enc_offset >= i1.enc_offset + i1.body_len);
    assert!(i2.seq > i1.seq);

    for f in [&encrypted, &plain, &again] {
        assert!(matches!(cb.open(f), Ok(Incoming::Data { .. })));
    }
}

#[test]
fn every_single_bit_flip_is_rejected_and_costs_the_receiver_nothing() {
    let (_a, _b, mut ca, mut cb) = open_pair(3);
    for encrypt in [true, false] {
        let frame = ca.seal(5, b"twenty bytes of body", encrypt).unwrap();
        let inventory = cb.rx_inventory();
        for bit in 0..frame.len() * 8 {
            let mut forged = frame.clone();
            forged[bit / 8] ^= 1 << (bit % 8);
            assert!(cb.open(&forged).is_err(), "bit {bit} flipped and the frame was accepted");
        }
        assert_eq!(cb.rx_inventory(), inventory, "rejected frames must not consume key material");
        // Truncated and extended frames.
        assert!(cb.open(&frame[..frame.len() - 1]).is_err());
        assert!(cb.open(&frame[..HEADER_LEN + TAG_LEN - 1]).is_err());
        let mut longer = frame.clone();
        longer.push(0);
        assert!(cb.open(&longer).is_err());
        // The genuine frame is still good after all of that.
        assert_eq!(cb.open(&frame).unwrap(), data(5, b"twenty bytes of body", encrypt));
    }
    assert!(cb.auth_failures() > 500, "most flips reach tag verification and count as forgeries");
    assert!(!cb.needs_key_rotation());
}

#[test]
fn replayed_and_reordered_frames_are_rejected() {
    let (_a, _b, mut ca, mut cb) = open_pair(4);
    let f1 = ca.seal(1, b"one", true).unwrap();
    let f2 = ca.seal(1, b"two", true).unwrap();
    let f3 = ca.seal(1, b"three", true).unwrap();

    assert_eq!(cb.open(&f1).unwrap(), data(1, b"one", true));
    assert!(matches!(cb.open(&f1), Err(ChannelError::Replay)));
    // f3 overtakes f2. f2 is then too old, exactly like a replay.
    assert_eq!(cb.open(&f3).unwrap(), data(1, b"three", true));
    assert!(matches!(cb.open(&f2), Err(ChannelError::Replay)));
    assert!(matches!(cb.open(&f3), Err(ChannelError::Replay)));
    assert_eq!(cb.auth_failures(), 0, "replays are rejected before the tag is examined");

    // The channel carries on.
    let f4 = ca.seal(1, b"four", true).unwrap();
    assert_eq!(cb.open(&f4).unwrap(), data(1, b"four", true));
}

#[test]
fn injected_frames_are_rejected_and_counted() {
    let (_a, _b, mut ca, mut cb) = open_pair(5);
    let mut rng = TestRng::new(55);
    let template = ca.seal(1, b"template body", true).unwrap();
    let info = frame_info(&template);

    let mut bad_tags = 0;
    for i in 0..2000u64 {
        let mut forged = if i % 2 == 0 {
            // A plausible header with a guessed body and tag.
            let mut f = template.clone();
            f[16..24].copy_from_slice(&(info.seq + 1 + rng.below(50)).to_le_bytes());
            let body_and_tag = rng.bytes(f.len() - HEADER_LEN);
            f[HEADER_LEN..].copy_from_slice(&body_and_tag);
            f
        } else {
            let len = rng.range(0, 200) as usize;
            rng.bytes(len)
        };
        if i % 7 == 0 && forged.len() > 40 {
            forged[0] = 1;
        }
        match cb.open(&forged) {
            Err(ChannelError::BadTag) => bad_tags += 1,
            Err(_) => {}
            Ok(msg) => panic!("forgery accepted: {msg:?}"),
        }
    }
    assert!(bad_tags >= 1000);
    assert_eq!(cb.auth_failures(), bad_tags);
    // Genuine traffic is unaffected.
    assert_eq!(cb.open(&template).unwrap(), data(1, b"template body", true));
}

#[test]
fn frames_are_bound_to_their_channel_and_direction() {
    let (_a, _b, mut ca, mut cb) = open_pair(6);
    let frame = ca.seal(1, b"for b only", true).unwrap();

    // Reflected back to its sender.
    assert!(matches!(ca.open(&frame), Err(ChannelError::WrongChannel)));

    // Presented on another relationship, with and without matching ids.
    let (_c, d) = relationship(66, GEOMETRY);
    let mut cd = d.open(PAD, ChannelConfig::default());
    assert!(matches!(cd.open(&frame), Err(ChannelError::BadTag)), "same ids, different key material");
    let (mut e, _f) = relationship(67, GEOMETRY);
    e.id = 9;
    let mut ce = e.open(PAD, ChannelConfig::default());
    assert!(matches!(ce.open(&frame), Err(ChannelError::WrongChannel)));

    assert_eq!(cb.open(&frame).unwrap(), data(1, b"for b only", true));

    // The reserved type cannot be sent as data, and unknown versions and
    // epochs are refused before any key material is touched.
    assert!(matches!(ca.seal(MSG_HELLO, b"x", false), Err(ChannelError::ReservedType)));
    let mut v2 = ca.seal(1, b"x", false).unwrap();
    v2[0] = 2;
    assert!(matches!(cb.open(&v2), Err(ChannelError::UnsupportedVersion)));
    let mut far_epoch = ca.seal(1, b"x", false).unwrap();
    far_epoch[12] = 2;
    assert!(matches!(cb.open(&far_epoch), Err(ChannelError::Pad(PadError::BadEpoch))));
    assert_eq!(cb.auth_failures(), 0);
}

#[test]
fn exhaustion_stops_sending_and_never_reuses() {
    let geometry = Geometry { keys: 1, masks: 20, enc_bytes: 100 };
    let (a, b) = relationship(7, geometry);
    let (mut ca, mut cb) = (a.open(PAD, ChannelConfig::default()), b.open(PAD, ChannelConfig::default()));

    // Encryption pad runs out first: 3 frames of 30 bytes fit, a 4th does not.
    let mut frames = Vec::new();
    for _ in 0..3 {
        frames.push(ca.seal(1, &[0xAB; 30], true).unwrap());
    }
    let inventory = ca.tx_inventory();
    assert_eq!(inventory, Inventory { masks_left: 17, enc_bytes_left: 10, keys_left: 0 });
    assert!(matches!(ca.seal(1, &[0xAB; 30], true), Err(ChannelError::Pad(PadError::Exhausted))));
    assert_eq!(ca.tx_inventory(), inventory, "a refused frame consumes nothing");
    // Smaller and unencrypted frames still go out.
    frames.push(ca.seal(1, &[0xAB; 10], true).unwrap());
    assert!(matches!(ca.seal(1, &[1], true), Err(ChannelError::Pad(PadError::Exhausted))));

    // Then the masks run out.
    for _ in 0..16 {
        frames.push(ca.seal(1, b"auth only", false).unwrap());
    }
    assert_eq!(ca.tx_inventory(), Inventory { masks_left: 0, enc_bytes_left: 0, keys_left: 0 });
    for _ in 0..3 {
        assert!(matches!(ca.seal(1, b"", false), Err(ChannelError::Pad(PadError::Exhausted))));
        assert!(matches!(ca.hello(), Err(ChannelError::Pad(PadError::Exhausted))));
    }

    // Every frame used a distinct mask and disjoint pad, and all arrive.
    let mut seqs: Vec<u64> = frames.iter().map(|f| frame_info(f).seq).collect();
    seqs.dedup();
    assert_eq!(seqs, (0..20).collect::<Vec<u64>>());
    for f in &frames {
        assert!(matches!(cb.open(f), Ok(Incoming::Data { .. })));
    }
    // Reopening an exhausted pad does not bring anything back.
    drop(ca);
    let mut ca = a.open(PAD, ChannelConfig::default());
    assert!(matches!(ca.seal(1, b"", false), Err(ChannelError::Pad(PadError::Exhausted))));
}

#[test]
fn consumed_material_is_erased_at_both_ends() {
    let (a, b, mut ca, mut cb) = open_pair(8);
    let original_masks = a.tx.masks.snapshot();
    let original_enc = a.tx.enc.snapshot();
    assert_eq!(original_masks, b.rx.masks.snapshot());

    let f1 = ca.seal(1, &[0x11; 40], true).unwrap();
    let f2 = ca.seal(1, &[0x22; 24], true).unwrap();
    let f3 = ca.seal(1, &[0x33; 16], true).unwrap();

    // Sender: three masks and 80 pad bytes are gone, the rest untouched.
    let (masks, enc) = (a.tx.masks.snapshot(), a.tx.enc.snapshot());
    assert!(masks[..48].iter().all(|&x| x == 0));
    assert_eq!(masks[48..], original_masks[48..]);
    assert!(enc[..80].iter().all(|&x| x == 0));
    assert_eq!(enc[80..], original_enc[80..]);

    // Receiver: nothing is erased until a frame is accepted.
    assert_eq!(b.rx.masks.snapshot(), original_masks);
    cb.open(&f1).unwrap();
    let (masks, enc) = (b.rx.masks.snapshot(), b.rx.enc.snapshot());
    assert!(masks[..16].iter().all(|&x| x == 0));
    assert_eq!(masks[16..], original_masks[16..]);
    assert!(enc[..40].iter().all(|&x| x == 0));
    assert_eq!(enc[40..], original_enc[40..]);

    // f2 is lost. Accepting f3 also erases what f2 would have used, so a
    // later compromise of this machine cannot decrypt the intercepted f2.
    cb.open(&f3).unwrap();
    let (masks, enc) = (b.rx.masks.snapshot(), b.rx.enc.snapshot());
    assert!(masks[..48].iter().all(|&x| x == 0));
    assert!(enc[..80].iter().all(|&x| x == 0));
    assert!(matches!(cb.open(&f2), Err(ChannelError::Replay)));
}

#[test]
fn a_restarted_receiver_is_resynchronized_by_its_hello() {
    let (a, b, mut ca, mut cb) = open_pair(9);
    for i in 0..3u8 {
        let f = ca.seal(1, &[i], true).unwrap();
        assert_eq!(cb.open(&f).unwrap(), data(1, &[i], true));
    }

    // The sender restarts. It resumes beyond everything it reserved, and
    // the receiver simply sees a gap.
    drop(ca);
    let mut ca = a.open(PAD, ChannelConfig::default());
    let f = ca.seal(1, b"after sender restart", true).unwrap();
    assert!(frame_info(&f).seq > 3);
    assert_eq!(cb.open(&f).unwrap(), data(1, b"after sender restart", true));

    // The receiver restarts. It abandons the rest of its reserved chunk, so
    // the sender's next frames look like replays until it hears the hello.
    drop(cb);
    let mut cb = b.open(PAD, ChannelConfig::default());
    let lost = ca.seal(1, b"lost", true).unwrap();
    assert!(matches!(cb.open(&lost), Err(ChannelError::Replay)));

    let hello = cb.hello().unwrap();
    assert_eq!(ca.open(&hello).unwrap(), Incoming::Hello);
    let f = ca.seal(1, b"after resync", true).unwrap();
    assert_eq!(cb.open(&f).unwrap(), data(1, b"after resync", true));

    // A hello is idempotent, and one that arrives late is harmless.
    let again = cb.hello().unwrap();
    let before = ca.tx_inventory();
    assert_eq!(ca.open(&again).unwrap(), Incoming::Hello);
    assert_eq!(ca.tx_inventory(), before);
}

#[test]
fn both_ends_recover_from_a_simultaneous_power_loss_without_help() {
    let (a, b, mut ca, mut cb) = open_pair(10);
    for i in 0..20u8 {
        let f = ca.seal(1, &[i; 10], true).unwrap();
        cb.open(&f).unwrap();
        let g = cb.seal(1, &[i; 10], true).unwrap();
        ca.open(&g).unwrap();
    }
    drop((ca, cb));
    a.crash_losing_everything();
    b.crash_losing_everything();
    let (mut ca, mut cb) = (a.open(PAD, ChannelConfig::default()), b.open(PAD, ChannelConfig::default()));

    // Each restarted sender lands beyond its receiver's ceiling, so traffic
    // flows at once in both directions, hellos included.
    let f = ca.seal(1, b"a is back", true).unwrap();
    assert_eq!(cb.open(&f).unwrap(), data(1, b"a is back", true));
    let g = cb.seal(1, b"b is back", true).unwrap();
    assert_eq!(ca.open(&g).unwrap(), data(1, b"b is back", true));
    assert_eq!(cb.open(&ca.hello().unwrap()).unwrap(), Incoming::Hello);
    assert_eq!(ca.open(&cb.hello().unwrap()).unwrap(), Incoming::Hello);
}

#[test]
fn forgery_pressure_triggers_a_key_rotation_instead_of_closing_the_channel() {
    let (a, b) = relationship(11, GEOMETRY);
    let cfg = ChannelConfig { rotate_after_failures: 3, ..ChannelConfig::default() };
    let (mut ca, mut cb) = (a.open(PAD, cfg), b.open(PAD, cfg));
    let original_keys = b.rx.keys.snapshot();

    let genuine = ca.seal(1, b"hello", true).unwrap();
    for bit in [300usize, 301, 302] {
        let mut forged = genuine.clone();
        forged[bit / 8] ^= 1 << (bit % 8);
        assert!(matches!(cb.open(&forged), Err(ChannelError::BadTag)));
    }
    assert!(cb.needs_key_rotation());
    // The channel is still open under attack.
    assert_eq!(cb.open(&genuine).unwrap(), data(1, b"hello", true));

    // The receiver asks for a new key in its hello, twice. The sender moves
    // forward exactly one epoch.
    let (h1, h2) = (cb.hello().unwrap(), cb.hello().unwrap());
    assert_eq!(ca.open(&h1).unwrap(), Incoming::Hello);
    assert_eq!(ca.open(&h2).unwrap(), Incoming::Hello);
    let rotated = ca.seal(1, b"under the new key", true).unwrap();
    assert_eq!(frame_info(&genuine).epoch, 0);
    assert_eq!(frame_info(&rotated).epoch, 1);
    assert_eq!(cb.open(&rotated).unwrap(), data(1, b"under the new key", true));
    assert_eq!(cb.auth_failures(), 0);
    assert!(!cb.needs_key_rotation());

    // The old key is erased at both ends and the unused ones are intact.
    for keys in [a.tx.keys.snapshot(), b.rx.keys.snapshot()] {
        assert!(keys[..16].iter().all(|&x| x == 0));
        assert_eq!(keys[16..], original_keys[16..]);
    }
    assert_eq!(ca.tx_inventory().keys_left, 2);

    // Rotation survives a restart of both ends.
    drop((ca, cb));
    let (mut ca, mut cb) = (a.open(PAD, cfg), b.open(PAD, cfg));
    let f = ca.seal(1, b"still epoch one", true).unwrap();
    assert_eq!(frame_info(&f).epoch, 1);
    assert_eq!(cb.open(&f).unwrap(), data(1, b"still epoch one", true));

    // With no new forgeries, a further hello asks for nothing.
    let h = cb.hello().unwrap();
    assert_eq!(ca.open(&h).unwrap(), Incoming::Hello);
    assert_eq!(frame_info(&ca.seal(1, b"x", false).unwrap()).epoch, 1);
}

#[test]
fn an_unanswered_opening_hello_costs_one_mask_however_often_it_is_sent() {
    let (_a, _b, mut ca, mut cb) = open_pair(12);
    let before = cb.tx_inventory().masks_left;
    let first = cb.connect().unwrap();
    for _ in 0..40 {
        // Forty connections that nobody authentic answered.
        assert_eq!(cb.connect().unwrap(), first);
    }
    assert_eq!(before - cb.tx_inventory().masks_left, 1);

    // The real peer arrives. Each accepts the other's opening hello and
    // answers once.
    let opening_a = ca.connect().unwrap();
    assert_eq!(ca.open(&first).unwrap(), Incoming::Hello);
    assert_eq!(cb.open(&opening_a).unwrap(), Incoming::Hello);
    let (answer_a, answer_b) = (ca.hello_reply().unwrap().unwrap(), cb.hello_reply().unwrap().unwrap());
    assert_eq!(cb.open(&answer_a).unwrap(), Incoming::Hello);
    assert_eq!(ca.open(&answer_b).unwrap(), Incoming::Hello);
    assert!(ca.is_established() && cb.is_established());
    // The next connection opens with a new frame.
    assert_ne!(cb.connect().unwrap(), first);
}

#[test]
fn a_reused_hello_the_peer_already_accepted_still_leads_to_establishment() {
    // First connection: B accepts A's opening hello, but everything B sends
    // is lost.
    let (_a, _b, mut ca, mut cb) = open_pair(13);
    let opening_a = ca.connect().unwrap();
    let _lost = cb.connect().unwrap();
    assert_eq!(cb.open(&opening_a).unwrap(), Incoming::Hello);
    let _lost = cb.hello_reply().unwrap();

    // Second connection: A resends the same hello, which B now treats as a
    // replay. B has heard from A, so it opens with a fresh hello, and A's
    // answer completes the exchange.
    assert_eq!(ca.connect().unwrap(), opening_a);
    let opening_b = cb.connect().unwrap();
    assert!(matches!(cb.open(&opening_a), Err(ChannelError::Replay)));
    assert_eq!(ca.open(&opening_b).unwrap(), Incoming::Hello);
    let answer = ca.hello_reply().unwrap().unwrap();
    assert_eq!(cb.open(&answer).unwrap(), Incoming::Hello);
    assert!(ca.is_established() && cb.is_established());
    let f = ca.seal(1, b"through", true).unwrap();
    assert_eq!(cb.open(&f).unwrap(), data(1, b"through", true));
}

#[test]
fn a_rotation_request_with_no_key_left_does_not_break_the_handshake() {
    let geometry = Geometry { keys: 1, masks: 200, enc_bytes: 4096 };
    let (a, b) = relationship(14, geometry);
    let cfg = ChannelConfig { rotate_after_failures: 3, ..ChannelConfig::default() };
    let (mut ca, mut cb) = (a.open(PAD, cfg), b.open(PAD, cfg));
    let genuine = ca.seal(1, b"x", true).unwrap();
    for bit in [300usize, 301, 302] {
        let mut forged = genuine.clone();
        forged[bit / 8] ^= 1 << (bit % 8);
        assert!(matches!(cb.open(&forged), Err(ChannelError::BadTag)));
    }
    assert!(cb.needs_key_rotation());

    // There is no second key. The hello must still be accepted, and traffic
    // must continue under the old one.
    let hello = cb.connect().unwrap();
    assert_eq!(ca.open(&hello).unwrap(), Incoming::Hello);
    let f = ca.seal(1, b"still works", true).unwrap();
    assert_eq!(frame_info(&f).epoch, 0);
    assert_eq!(cb.open(&genuine).unwrap(), data(1, b"x", true));
    assert_eq!(cb.open(&f).unwrap(), data(1, b"still works", true));
    assert!(cb.needs_key_rotation(), "the alarm stays up until the relationship is re-keyed");
}

#[test]
fn an_erased_encryption_pad_is_refused_instead_of_sending_plaintext() {
    let (a, _b, mut ca, _cb) = open_pair(15);
    // The medium lost the pad, as after a provisioning write that never
    // reached it.
    let mut enc = a.tx.enc.clone();
    let len = enc.snapshot().len();
    enc.write_at(0, &vec![0u8; len]).unwrap();
    assert!(matches!(ca.seal(1, &[7u8; 32], true), Err(ChannelError::Pad(PadError::Corrupt(_)))));
    // Frames that are only authenticated do not touch that region.
    assert!(ca.seal(1, b"auth only", false).is_ok());
}
