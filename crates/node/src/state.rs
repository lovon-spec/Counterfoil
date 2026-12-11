//! Durable validator state, checkpoints and fingerprint-verified state transfer.
//!
//! Each validator stores its non-secret durable state under
//! `<root>/validator-<i>/state/`:
//!
//! * `fence.rec`: a double-buffered [`DurableRecord`] holding `[round_fence, clean]`.
//!   Before sending any safety-relevant consensus message for round `r >= round_fence`,
//!   the fence is durably advanced by [`FENCE_CHUNK`] rounds. On a crash, the
//!   restarted validator stays muted through `round_fence`, so it can never
//!   equivocate on any round it may have participated in before dying. On a
//!   clean shutdown, after sending stops, `[max_acted_round, 1]` is committed
//!   so no extra rounds are muted.
//! * `snapshot.0` / `snapshot.1`: two alternating full-state files guarded by
//!   a generation counter and a CRC32 checksum. Each save writes to the older
//!   slot and syncs, so a crash mid-write leaves the previous intact snapshot
//!   untouched.
//!
//! # Checkpoints and catch-up without hashes
//!
//! Every honest validator takes a checkpoint at the first committed round in
//! each bucket of [`CHECKPOINT_INTERVAL`] rounds and retains the last
//! [`RETAIN_CHECKPOINTS`]. Because Simple-IT delivers the same sequence of
//! committed rounds to every honest validator and [`itl_ledger::Ledger::encode_snapshot`]
//! is canonical, all honest validators produce byte-identical checkpoints.
//!
//! A lagging or restarted validator queries peers (`Query`), collects pairwise
//! fingerprints (`Offer`), picks the highest `(round, height)` offered by at
//! least `f + 1` distinct peers, pulls the full snapshot from *one* offering
//! peer (`Pull` / `Data`), and accepts it only if its pairwise fingerprints
//! match at least `f + 1` distinct offers (guaranteeing at least one honest
//! peer vouches for those exact bytes) and the ledger decodes cleanly with
//! conserved genesis supply. If a Byzantine peer sends bogus data or stays
//! silent, the next offering peer is pulled instead.

use crate::NodeError;
use itl_consensus::{Fingerprinter, Round};
use itl_ledger::{AccountId, Op};
use itl_pad::record::{self, DurableRecord, RECORD_LEN};
use itl_pad::store::FileStore;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// Take a deterministic checkpoint at the first committed round in each
/// bucket of this many rounds. Smaller than consensus `RETAIN_ROUNDS` (256) so
/// a validator that catches up can smoothly attach to live rounds.
pub const CHECKPOINT_INTERVAL: Round = 32;

/// Number of recent checkpoints kept by each validator so peers around a
/// boundary transition always share at least one common checkpoint.
pub const RETAIN_CHECKPOINTS: usize = 4;

/// Rounds reserved per durable write-ahead fence update.
pub const FENCE_CHUNK: Round = 32;

/// Maximum serialized ledger snapshot size accepted over the network or from disk.
pub const MAX_CHECKPOINT_BYTES: usize = 4 << 20;

const SNAPSHOT_MAGIC: [u8; 4] = *b"CFST";
const SNAPSHOT_VERSION: u32 = 1;
const SNAPSHOT_HEADER_LEN: usize = 4 + 4 + 8 + 4; // magic + version + generation + payload_len
const MAX_OFFER_KEYS: usize = 16;

/// A deterministic ledger snapshot taken at a committed consensus round.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Checkpoint {
    pub round: Round,
    pub height: u64,
    pub ledger: Vec<u8>,
}

/// Canonical byte string fingerprinted for a checkpoint.
pub fn checkpoint_fingerprint_bytes(round: Round, height: u64, ledger: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(27 + ledger.len());
    out.extend_from_slice(b"itl.ckpt.v1");
    out.extend_from_slice(&round.to_le_bytes());
    out.extend_from_slice(&height.to_le_bytes());
    out.extend_from_slice(ledger);
    out
}

/// Complete durable application state of one validator.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PersistedState {
    pub last_delivered_round: Round,
    pub height: u64,
    pub ledger: Vec<u8>,
    pub requests: BTreeMap<(AccountId, u64), Op>,
    pub checkpoints: Vec<Checkpoint>,
    /// Active uncommitted consensus rounds saved on clean shutdown so even a
    /// full-committee restart resumes without losing liveness or equivocating.
    pub consensus: Option<Vec<u8>>,
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = !0u32;
    for &byte in data {
        crc ^= byte as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

impl PersistedState {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&self.last_delivered_round.to_le_bytes());
        out.extend_from_slice(&self.height.to_le_bytes());
        out.extend_from_slice(&(self.ledger.len() as u32).to_le_bytes());
        out.extend_from_slice(&self.ledger);

        out.extend_from_slice(&(self.requests.len() as u32).to_le_bytes());
        for (&(sender, nonce), op) in &self.requests {
            out.extend_from_slice(&sender.to_le_bytes());
            out.extend_from_slice(&nonce.to_le_bytes());
            op.encode(&mut out);
        }

        out.extend_from_slice(&(self.checkpoints.len() as u32).to_le_bytes());
        for ckpt in &self.checkpoints {
            out.extend_from_slice(&ckpt.round.to_le_bytes());
            out.extend_from_slice(&ckpt.height.to_le_bytes());
            out.extend_from_slice(&(ckpt.ledger.len() as u32).to_le_bytes());
            out.extend_from_slice(&ckpt.ledger);
        }
        match &self.consensus {
            Some(bytes) => {
                out.push(1);
                out.extend_from_slice(&(bytes.len() as u32).to_le_bytes());
                out.extend_from_slice(bytes);
            }
            None => out.push(0),
        }
        out
    }

    pub fn decode(bytes: &[u8]) -> Option<Self> {
        let mut at = 0usize;
        let take = |at: &mut usize, n: usize| -> Option<&[u8]> {
            let end = at.checked_add(n)?;
            let chunk = bytes.get(*at..end)?;
            *at = end;
            Some(chunk)
        };
        let read_u32 = |at: &mut usize| -> Option<u32> { Some(u32::from_le_bytes(take(at, 4)?.try_into().ok()?)) };
        let read_u64 = |at: &mut usize| -> Option<u64> { Some(u64::from_le_bytes(take(at, 8)?.try_into().ok()?)) };

        let last_delivered_round = read_u64(&mut at)?;
        let height = read_u64(&mut at)?;
        let ledger_len = read_u32(&mut at)? as usize;
        if ledger_len > MAX_CHECKPOINT_BYTES {
            return None;
        }
        let ledger = take(&mut at, ledger_len)?.to_vec();

        let req_count = read_u32(&mut at)? as usize;
        let mut requests = BTreeMap::new();
        for _ in 0..req_count {
            let sender = read_u32(&mut at)?;
            let nonce = read_u64(&mut at)?;
            let (op, used) = Op::decode(bytes.get(at..)?)?;
            at += used;
            requests.insert((sender, nonce), op);
        }

        let ckpt_count = read_u32(&mut at)? as usize;
        if ckpt_count > RETAIN_CHECKPOINTS * 2 {
            return None;
        }
        let mut checkpoints = Vec::with_capacity(ckpt_count);
        for _ in 0..ckpt_count {
            let round = read_u64(&mut at)?;
            let ckpt_height = read_u64(&mut at)?;
            let len = read_u32(&mut at)? as usize;
            if len > MAX_CHECKPOINT_BYTES {
                return None;
            }
            let ckpt_ledger = take(&mut at, len)?.to_vec();
            checkpoints.push(Checkpoint { round, height: ckpt_height, ledger: ckpt_ledger });
        }
        let consensus = match take(&mut at, 1)?[0] {
            0 => None,
            1 => {
                let len = read_u32(&mut at)? as usize;
                if len > MAX_CHECKPOINT_BYTES {
                    return None;
                }
                Some(take(&mut at, len)?.to_vec())
            }
            _ => return None,
        };
        if at != bytes.len() {
            return None;
        }
        Some(Self { last_delivered_round, height, ledger, requests, checkpoints, consensus })
    }
}

fn wrap_snapshot(generation: u64, payload: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SNAPSHOT_HEADER_LEN + payload.len() + 4);
    out.extend_from_slice(&SNAPSHOT_MAGIC);
    out.extend_from_slice(&SNAPSHOT_VERSION.to_le_bytes());
    out.extend_from_slice(&generation.to_le_bytes());
    out.extend_from_slice(&(payload.len() as u32).to_le_bytes());
    out.extend_from_slice(payload);
    let crc = crc32(&out);
    out.extend_from_slice(&crc.to_le_bytes());
    out
}

fn unwrap_snapshot(bytes: &[u8]) -> Option<(u64, PersistedState)> {
    if bytes.len() < SNAPSHOT_HEADER_LEN + 4 {
        return None;
    }
    let (body, crc_bytes) = bytes.split_at(bytes.len() - 4);
    if crc32(body) != u32::from_le_bytes(crc_bytes.try_into().ok()?) {
        return None;
    }
    if body[..4] != SNAPSHOT_MAGIC || u32::from_le_bytes(body[4..8].try_into().ok()?) != SNAPSHOT_VERSION {
        return None;
    }
    let generation = u64::from_le_bytes(body[8..16].try_into().ok()?);
    let payload_len = u32::from_le_bytes(body[16..20].try_into().ok()?) as usize;
    if body.len() != SNAPSHOT_HEADER_LEN + payload_len {
        return None;
    }
    let state = PersistedState::decode(&body[SNAPSHOT_HEADER_LEN..])?;
    Some((generation, state))
}

#[cfg(unix)]
fn owner_only_dir(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o700))
}

#[cfg(not(unix))]
fn owner_only_dir(_path: &Path) -> std::io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn owner_only_file(file: &File) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    file.set_permissions(fs::Permissions::from_mode(0o600))
}

#[cfg(not(unix))]
fn owner_only_file(_file: &File) -> std::io::Result<()> {
    Ok(())
}

/// Crash-safe disk store for one validator's state and round fence.
pub struct StateStore {
    dir: PathBuf,
    fence_rec: DurableRecord<FileStore, 2>,
    fence: Round,
    snapshot_gen: u64,
    snapshot_slot: u8,
}

impl StateStore {
    /// Open or initialize `<dir>`. Returns the store, the latest intact
    /// persisted state (if any), the durable round fence, and whether the last
    /// exit was a clean shutdown (`true`) or a crash (`false`).
    pub fn open(dir: &Path) -> Result<(Self, Option<PersistedState>, Round, bool), NodeError> {
        let created = !dir.exists();
        fs::create_dir_all(dir)?;
        if created {
            let _ = owner_only_dir(dir);
        }

        let fence_path = dir.join("fence.rec");
        if !fence_path.exists() {
            let mut f = OpenOptions::new().read(true).write(true).create_new(true).open(&fence_path)?;
            owner_only_file(&f)?;
            f.write_all(&vec![0u8; RECORD_LEN as usize])?;
            f.sync_all()?;
            drop(f);
            let mut store = FileStore::open(&fence_path)?;
            record::format(&mut store, [0u64, 1u64])?;
        }
        let (fence_rec, [fence, clean]) = DurableRecord::<FileStore, 2>::open(FileStore::open(&fence_path)?)?;

        let mut best: Option<(u64, u8, PersistedState)> = None;
        for slot in 0..2u8 {
            let path = dir.join(format!("snapshot.{slot}"));
            let Ok(mut file) = File::open(&path) else { continue };
            let mut raw = Vec::new();
            if file.read_to_end(&mut raw).is_err() {
                continue;
            }
            if let Some((gen, state)) = unwrap_snapshot(&raw) {
                if best.as_ref().is_none_or(|b| gen > b.0) {
                    best = Some((gen, slot, state));
                }
            }
        }
        let (snapshot_gen, snapshot_slot, state) = match best {
            Some((gen, slot, state)) => (gen, slot, Some(state)),
            None => (0, 1, None),
        };
        Ok((Self { dir: dir.to_path_buf(), fence_rec, fence, snapshot_gen, snapshot_slot }, state, fence, clean != 0))
    }

    /// Current durable round fence.
    pub fn fence(&self) -> Round {
        self.fence
    }

    /// Ensure `round` lies strictly below the durable fence before any
    /// safety-relevant consensus message for `round` is sent on the wire.
    pub fn ensure_fence(&mut self, round: Round) -> Result<(), NodeError> {
        if round >= self.fence {
            let next = round.saturating_add(FENCE_CHUNK);
            self.fence_rec.commit([next, 0])?;
            self.fence = next;
        }
        Ok(())
    }

    /// Durably write `state` to the inactive snapshot slot.
    pub fn save_snapshot(&mut self, state: &PersistedState) -> Result<(), NodeError> {
        let next_slot = 1 - self.snapshot_slot;
        let next_gen = self.snapshot_gen + 1;
        let encoded = wrap_snapshot(next_gen, &state.encode());
        let path = self.dir.join(format!("snapshot.{next_slot}"));
        let mut file = OpenOptions::new().write(true).create(true).truncate(true).open(&path)?;
        owner_only_file(&file)?;
        file.write_all(&encoded)?;
        file.sync_all()?;
        self.snapshot_slot = next_slot;
        self.snapshot_gen = next_gen;
        Ok(())
    }

    /// Finalize a clean shutdown after the validator has stopped sending
    /// consensus messages: persist the final snapshot, then tighten the round
    /// fence to the exact highest round acted on.
    pub fn finish_clean(&mut self, state: &PersistedState, max_acted: Round) -> Result<(), NodeError> {
        self.save_snapshot(state)?;
        self.fence_rec.commit([max_acted, 1])?;
        self.fence = max_acted;
        Ok(())
    }
}

/// Result of feeding a `StateMsg::Data` reply into [`CatchUp`].
#[derive(Debug, PartialEq, Eq)]
pub enum DataOutcome {
    /// Verified by `f + 1` distinct peers' fingerprints and valid against genesis.
    Verified(Checkpoint),
    /// Rejected (mismatch or invalid ledger); pull the next peer if any.
    Retry(Option<(u32, Round)>),
    /// Unexpected, unsolicited, or obsolete data; ignored.
    Ignored,
}

/// Pure state machine for fingerprint-verified checkpoint transfer.
pub struct CatchUp {
    f: usize,
    /// Offers grouped by `(round, height)`: peer -> pairwise fingerprint.
    offers: BTreeMap<(Round, u64), BTreeMap<u32, [u8; 16]>>,
    /// Peers already pulled for `(round, height)`.
    pulled: BTreeMap<(Round, u64), BTreeSet<u32>>,
    /// One pull in flight: `(peer, round, height, sent_at)`.
    in_flight: Option<(u32, Round, u64, Instant)>,
    last_query: Option<Instant>,
}

impl CatchUp {
    pub fn new(f: usize) -> Self {
        Self { f, offers: BTreeMap::new(), pulled: BTreeMap::new(), in_flight: None, last_query: None }
    }

    pub fn has_in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Whether a fresh `Query` should be broadcast now.
    pub fn should_query(&mut self, now: Instant, interval: Duration) -> bool {
        if self.in_flight.is_some() {
            return false;
        }
        if self.last_query.is_some_and(|t| now.duration_since(t) < interval) {
            return false;
        }
        self.last_query = Some(now);
        true
    }

    /// Record a peer's `Offer`. Returns `(peer, round)` if a `Pull` should be sent now.
    pub fn on_offer(
        &mut self,
        from: u32,
        round: Round,
        height: u64,
        fp: [u8; 16],
        local_round: Round,
        now: Instant,
    ) -> Option<(u32, Round)> {
        if round <= local_round {
            return None;
        }
        self.offers.entry((round, height)).or_default().entry(from).or_insert(fp);
        while self.offers.len() > MAX_OFFER_KEYS {
            if let Some(oldest) = self.offers.keys().next().copied() {
                self.offers.remove(&oldest);
                self.pulled.remove(&oldest);
            }
        }
        self.maybe_pull(local_round, now)
    }

    /// Process a `Data` response. Only accepted for the currently pulled
    /// `(peer, round, height)`. Verifies that at least `f + 1` offering peers'
    /// pairwise fingerprints match the payload and `validate(&ckpt.ledger)` succeeds.
    pub fn on_data<F: Fingerprinter>(
        &mut self,
        from: u32,
        ckpt: Checkpoint,
        local_round: Round,
        fp: &F,
        validate: impl Fn(&[u8]) -> bool,
        now: Instant,
    ) -> DataOutcome {
        let Some((expected_peer, expected_round, expected_height, _)) = self.in_flight else {
            return DataOutcome::Ignored;
        };
        if (from, ckpt.round, ckpt.height) != (expected_peer, expected_round, expected_height) {
            return DataOutcome::Ignored;
        }
        self.in_flight = None;
        if ckpt.round <= local_round {
            self.on_installed(local_round);
            return DataOutcome::Ignored;
        }

        let fp_input = checkpoint_fingerprint_bytes(ckpt.round, ckpt.height, &ckpt.ledger);
        let matching = self
            .offers
            .get(&(ckpt.round, ckpt.height))
            .map(|peers| peers.iter().filter(|(&peer, &offered)| fp.fingerprint(peer, &fp_input) == offered).count())
            .unwrap_or(0);

        if matching > self.f && validate(&ckpt.ledger) {
            self.on_installed(ckpt.round);
            return DataOutcome::Verified(ckpt);
        }

        DataOutcome::Retry(self.maybe_pull(local_round, now))
    }

    /// Expire a stalled pull and try the next offering peer if one exists.
    pub fn on_tick(&mut self, now: Instant, pull_timeout: Duration, local_round: Round) -> Option<(u32, Round)> {
        if let Some((_, _, _, sent_at)) = self.in_flight {
            if now.duration_since(sent_at) >= pull_timeout {
                self.in_flight = None;
                return self.maybe_pull(local_round, now);
            }
        }
        None
    }

    /// Discard obsolete offers at or below `round`.
    pub fn on_installed(&mut self, round: Round) {
        self.offers.retain(|&(r, _), _| r > round);
        self.pulled.retain(|&(r, _), _| r > round);
        if self.in_flight.is_some_and(|(_, r, _, _)| r <= round) {
            self.in_flight = None;
        }
    }

    fn maybe_pull(&mut self, local_round: Round, now: Instant) -> Option<(u32, Round)> {
        if self.in_flight.is_some() {
            return None;
        }
        // Highest `(round, height)` above `local_round` with at least `f + 1`
        // offers and at least one peer not yet pulled.
        for (&(round, height), peers) in self.offers.iter().rev() {
            if round <= local_round || peers.len() < self.f + 1 {
                continue;
            }
            let tried = self.pulled.entry((round, height)).or_default();
            if let Some(&peer) = peers.keys().find(|p| !tried.contains(p)) {
                tried.insert(peer);
                self.in_flight = Some((peer, round, height, now));
                return Some((peer, round));
            }
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use itl_consensus::PolyFingerprinter;
    use itl_primitives::Fp127;

    fn make_fp(keys: [u128; 4]) -> PolyFingerprinter {
        PolyFingerprinter::new(keys.into_iter().map(Fp127::new).collect())
    }

    #[test]
    fn state_store_survives_torn_snapshot_and_tracks_fence() {
        let dir = std::env::temp_dir().join(format!("counterfoil-state-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);

        let (mut store, loaded, fence, clean) = StateStore::open(&dir).unwrap();
        assert!(loaded.is_none());
        assert_eq!(fence, 0);
        assert!(clean);

        store.ensure_fence(10).unwrap();
        assert_eq!(store.fence(), 10 + FENCE_CHUNK);
        // Inside the reserved chunk: no advance.
        store.ensure_fence(20).unwrap();
        assert_eq!(store.fence(), 10 + FENCE_CHUNK);

        let mut reqs = BTreeMap::new();
        reqs.insert((100, 0), Op::Transfer { from: 100, to: 101, amount: 50, fee: 8, nonce: 0 });
        let s1 = PersistedState {
            last_delivered_round: 32,
            height: 4,
            ledger: vec![1, 2, 3, 4],
            requests: reqs.clone(),
            checkpoints: vec![Checkpoint { round: 32, height: 4, ledger: vec![1, 2, 3, 4] }],
            consensus: None,
        };
        store.save_snapshot(&s1).unwrap();

        let s2 = PersistedState {
            last_delivered_round: 64,
            height: 7,
            ledger: vec![5, 6, 7],
            requests: BTreeMap::new(),
            checkpoints: vec![
                Checkpoint { round: 32, height: 4, ledger: vec![1, 2, 3, 4] },
                Checkpoint { round: 64, height: 7, ledger: vec![5, 6, 7] },
            ],
            consensus: Some(vec![9, 8, 7]),
        };
        store.save_snapshot(&s2).unwrap();
        drop(store);

        // Corrupt the newer snapshot slot (slot 1 held s2) to simulate a torn write.
        let corrupt_path = dir.join("snapshot.1");
        let mut raw = fs::read(&corrupt_path).unwrap();
        raw[12] ^= 0xff;
        fs::write(&corrupt_path, raw).unwrap();

        // Reopening falls back cleanly to s1 and keeps the crash fence!
        let (mut store, loaded, fence, clean) = StateStore::open(&dir).unwrap();
        assert_eq!(loaded, Some(s1));
        assert_eq!(fence, 10 + FENCE_CHUNK);
        assert!(!clean);

        // Clean shutdown tightens the fence to exact max_acted_round.
        store.finish_clean(&s2, 25).unwrap();
        drop(store);

        let (_store, loaded, fence, clean) = StateStore::open(&dir).unwrap();
        assert_eq!(loaded, Some(s2));
        assert_eq!(fence, 25);
        assert!(clean);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn catchup_rejects_byzantine_data_and_succeeds_from_honest_peer() {
        let now = Instant::now();
        let fp = make_fp([11, 22, 33, 44]); // validator 3's keys with peers 0, 1, 2
        let mut cu = CatchUp::new(1);

        let good_data = b"canonical-ledger-at-64".to_vec();
        let bad_data = b"forged-ledger-by-peer-0".to_vec();
        let good_input = checkpoint_fingerprint_bytes(64, 5, &good_data);
        let bad_input = checkpoint_fingerprint_bytes(64, 5, &bad_data);

        // Byzantine peer 0 offers a fake checkpoint at round 999999 alone -> never pulled.
        assert_eq!(cu.on_offer(0, 999_999, 1, [0xaa; 16], 0, now), None);

        // Peer 0 (Byzantine) offers bad_data at round 64, while honest peers 1 and 2 offer good_data.
        assert_eq!(cu.on_offer(0, 64, 5, fp.fingerprint(0, &bad_input), 0, now), None);
        // Second offer reaches f + 1 = 2; CatchUp pulls peer 0 (lowest id) first!
        let pull1 = cu.on_offer(1, 64, 5, fp.fingerprint(1, &good_input), 0, now);
        assert_eq!(pull1, Some((0, 64)));
        // Peer 2 also offers good_data while pull from 0 is in flight.
        assert_eq!(cu.on_offer(2, 64, 5, fp.fingerprint(2, &good_input), 0, now), None);

        // Unsolicited data from peer 2 while peer 0 is in flight is ignored.
        let good_ckpt = Checkpoint { round: 64, height: 5, ledger: good_data.clone() };
        let bad_ckpt = Checkpoint { round: 64, height: 5, ledger: bad_data };
        assert_eq!(cu.on_data(2, good_ckpt.clone(), 0, &fp, |_| true, now), DataOutcome::Ignored);

        // Peer 0 replies with its forged data: matches only peer 0 (< f + 1), rejected -> retries peer 1!
        let res1 = cu.on_data(0, bad_ckpt, 0, &fp, |_| true, now);
        assert_eq!(res1, DataOutcome::Retry(Some((1, 64))));

        // Peer 1 replies with genuine data: matches peers 1 and 2 (>= f + 1) -> Verified!
        let res2 = cu.on_data(1, good_ckpt.clone(), 0, &fp, |_| true, now);
        assert_eq!(res2, DataOutcome::Verified(good_ckpt));
    }

    #[test]
    fn catchup_retries_next_peer_when_pulled_peer_stays_silent() {
        let t0 = Instant::now();
        let fp = make_fp([11, 22, 33, 44]);
        let mut cu = CatchUp::new(1);

        let good_data = b"ledger-at-32".to_vec();
        let good_input = checkpoint_fingerprint_bytes(32, 2, &good_data);
        assert_eq!(cu.on_offer(0, 32, 2, fp.fingerprint(0, &good_input), 0, t0), None);
        assert_eq!(cu.on_offer(1, 32, 2, fp.fingerprint(1, &good_input), 0, t0), Some((0, 32)));

        // Before timeout: nothing.
        assert_eq!(cu.on_tick(t0 + Duration::from_millis(500), Duration::from_secs(1), 0), None);
        // After timeout: falls back to peer 1!
        assert_eq!(cu.on_tick(t0 + Duration::from_secs(2), Duration::from_secs(1), 0), Some((1, 32)));
        let ckpt = Checkpoint { round: 32, height: 2, ledger: good_data };
        assert_eq!(cu.on_data(1, ckpt.clone(), 0, &fp, |_| true, t0 + Duration::from_secs(2)), DataOutcome::Verified(ckpt));
    }
}
