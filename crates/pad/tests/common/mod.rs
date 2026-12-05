//! Shared test scaffolding: a relationship between two endpoints held in
//! memory stores the test can inspect and crash.

#![allow(dead_code)]

use itl_pad::channel::{Channel, ChannelConfig};
use itl_pad::pad::{DirStores, PadConfig, RxPad, TxPad};
use itl_pad::provision::{generate, mem_stores, Geometry, Role};
use itl_pad::store::{Fuse, MemStore};
use itl_testkit::TestRng;

pub fn clone_stores(s: &DirStores<MemStore>) -> DirStores<MemStore> {
    DirStores { cursor: s.cursor.clone(), keys: s.keys.clone(), masks: s.masks.clone(), enc: s.enc.clone() }
}

/// One endpoint's key material for a relationship.
pub struct Side {
    pub id: u32,
    pub peer: u32,
    pub tx: DirStores<MemStore>,
    pub rx: DirStores<MemStore>,
}

impl Side {
    /// Open the channel, as a process does when it starts.
    pub fn open(&self, pad: PadConfig, cfg: ChannelConfig) -> Channel<MemStore> {
        let tx = TxPad::open(clone_stores(&self.tx), pad).expect("open tx pad");
        let rx = RxPad::open(clone_stores(&self.rx), pad).expect("open rx pad");
        Channel::new(self.id, self.peer, tx, rx, cfg)
    }

    fn stores(&self) -> [&MemStore; 8] {
        let (t, r) = (&self.tx, &self.rx);
        [&t.cursor, &t.keys, &t.masks, &t.enc, &r.cursor, &r.keys, &r.masks, &r.enc]
    }

    /// Power loss: every unsynced write survives with probability one half.
    pub fn crash(&self, rng: &mut TestRng) {
        for store in self.stores() {
            store.crash(|| rng.chance(1, 2));
        }
    }

    /// Put all of this endpoint's stores on one fuse.
    pub fn attach_fuse(&self, fuse: &Fuse) {
        for store in self.stores() {
            store.attach_fuse(fuse.clone());
        }
    }

    /// Every mask below the sender's and the receiver's position must be
    /// gone from the medium itself, not just from the cached view.
    pub fn assert_masks_erased_durably(&self, tx_next: u64, rx_next: u64) {
        let tx = self.tx.masks.durable_snapshot();
        assert!(tx[..16 * tx_next as usize].iter().all(|&b| b == 0), "sender masks below {tx_next} survive on the medium");
        let rx = self.rx.masks.durable_snapshot();
        assert!(rx[..16 * rx_next as usize].iter().all(|&b| b == 0), "receiver masks below {rx_next} survive on the medium");
    }

    /// Power loss in which no unsynced write survives.
    pub fn crash_losing_everything(&self) {
        for store in self.stores() {
            store.crash(|| false);
        }
    }
}

/// Provision a relationship between endpoints 1 and 2.
pub fn relationship(seed: u64, geometry: Geometry) -> (Side, Side) {
    let mut rng = TestRng::new(seed);
    let a_to_b = generate(&mut rng, geometry).unwrap();
    let b_to_a = generate(&mut rng, geometry).unwrap();
    let a = Side {
        id: 1,
        peer: 2,
        tx: mem_stores(&a_to_b, Role::Sender).unwrap(),
        rx: mem_stores(&b_to_a, Role::Receiver).unwrap(),
    };
    let b = Side {
        id: 2,
        peer: 1,
        tx: mem_stores(&b_to_a, Role::Sender).unwrap(),
        rx: mem_stores(&a_to_b, Role::Receiver).unwrap(),
    };
    (a, b)
}

/// Header fields of a frame, read straight off the wire.
#[derive(Clone, Copy, Debug)]
pub struct FrameInfo {
    pub encrypted: bool,
    pub msg_type: u8,
    pub epoch: u32,
    pub seq: u64,
    pub enc_offset: u64,
    pub body_len: u64,
}

pub fn frame_info(frame: &[u8]) -> FrameInfo {
    FrameInfo {
        encrypted: frame[1] & 1 == 1,
        msg_type: frame[2],
        epoch: u32::from_le_bytes(frame[12..16].try_into().unwrap()),
        seq: u64::from_le_bytes(frame[16..24].try_into().unwrap()),
        enc_offset: u64::from_le_bytes(frame[24..32].try_into().unwrap()),
        body_len: u32::from_le_bytes(frame[32..36].try_into().unwrap()) as u64,
    }
}
