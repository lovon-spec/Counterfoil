//! A small durable record of counters that survives torn writes.
//!
//! The record lives in two slots a block apart. Each commit writes the slot
//! that does not hold the latest version and then syncs. A crash in the middle
//! of a commit can damage only the slot being written, and its checksum then
//! fails, so opening falls back to the previous version. That is safe for
//! write-ahead cursors: the new values are not acted on until the commit has
//! returned.
//!
//! The checksum guards against accidental corruption only. It is not a
//! security mechanism; whoever can write the disk already holds the pad.

use crate::store::BlockStore;
use crate::PadError;
use std::io;

const MAGIC: u32 = 0x4954_4c52; // "ITLR"
const SLOT_SPACING: u64 = 4096;

/// Size of the store a record needs.
pub const RECORD_LEN: u64 = 2 * SLOT_SPACING;

pub struct DurableRecord<S: BlockStore, const N: usize> {
    store: S,
    generation: u64,
    slot: u64,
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

fn encode<const N: usize>(generation: u64, values: &[u64; N]) -> Vec<u8> {
    let mut buf = Vec::with_capacity(20 + 8 * N);
    buf.extend_from_slice(&MAGIC.to_le_bytes());
    buf.extend_from_slice(&(N as u32).to_le_bytes());
    buf.extend_from_slice(&generation.to_le_bytes());
    for v in values {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    let crc = crc32(&buf);
    buf.extend_from_slice(&crc.to_le_bytes());
    buf
}

fn decode<const N: usize>(buf: &[u8]) -> Option<(u64, [u64; N])> {
    let (body, crc) = buf.split_at(buf.len() - 4);
    if crc32(body) != u32::from_le_bytes(crc.try_into().ok()?) {
        return None;
    }
    if body[..4] != MAGIC.to_le_bytes() || body[4..8] != (N as u32).to_le_bytes() {
        return None;
    }
    let generation = u64::from_le_bytes(body[8..16].try_into().ok()?);
    let mut values = [0u64; N];
    for (i, v) in values.iter_mut().enumerate() {
        *v = u64::from_le_bytes(body[16 + 8 * i..24 + 8 * i].try_into().ok()?);
    }
    Some((generation, values))
}

/// Initialize a store with a first version of the record.
pub fn format<S: BlockStore, const N: usize>(store: &mut S, values: [u64; N]) -> io::Result<()> {
    if store.len() < RECORD_LEN {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, "record store too small"));
    }
    let len = encode(0, &values).len();
    store.write_at(SLOT_SPACING, &vec![0u8; len])?;
    store.write_at(0, &encode(1, &values))?;
    store.sync()
}

impl<S: BlockStore, const N: usize> DurableRecord<S, N> {
    /// Open a record and return its latest intact version.
    pub fn open(mut store: S) -> Result<(Self, [u64; N]), PadError> {
        if store.len() < RECORD_LEN {
            return Err(PadError::Corrupt("record store too small"));
        }
        let mut best: Option<(u64, u64, [u64; N])> = None;
        for slot in 0..2u64 {
            let mut buf = vec![0u8; 20 + 8 * N];
            store.read_at(slot * SLOT_SPACING, &mut buf)?;
            if let Some((generation, values)) = decode::<N>(&buf) {
                if best.as_ref().is_none_or(|b| generation > b.0) {
                    best = Some((generation, slot, values));
                }
            }
        }
        let (generation, slot, values) = best.ok_or(PadError::Corrupt("no intact cursor record"))?;
        Ok((Self { store, generation, slot }, values))
    }

    /// Durably replace the record. On return the new values are on disk.
    pub fn commit(&mut self, values: [u64; N]) -> io::Result<()> {
        let slot = 1 - self.slot;
        self.store.write_at(slot * SLOT_SPACING, &encode(self.generation + 1, &values))?;
        self.store.sync()?;
        self.slot = slot;
        self.generation += 1;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::MemStore;

    #[test]
    fn crc32_reference_value() {
        assert_eq!(crc32(b"123456789"), 0xCBF4_3926);
    }

    #[test]
    fn commits_survive_and_torn_commits_fall_back() {
        let handle = MemStore::new(vec![0u8; RECORD_LEN as usize]);
        format(&mut handle.clone(), [1u64, 2, 3]).unwrap();

        let (mut rec, values) = DurableRecord::<_, 3>::open(handle.clone()).unwrap();
        assert_eq!(values, [1, 2, 3]);
        rec.commit([4, 5, 6]).unwrap();
        rec.commit([7, 8, 9]).unwrap();
        let (_, values) = DurableRecord::<_, 3>::open(handle.clone()).unwrap();
        assert_eq!(values, [7, 8, 9]);

        // A commit whose write never reaches the disk leaves the old version.
        let mut torn = handle.clone();
        torn.write_at(SLOT_SPACING, &encode(99, &[10u64, 11, 12])).unwrap();
        handle.crash(|| false);
        let (_, values) = DurableRecord::<_, 3>::open(handle.clone()).unwrap();
        assert_eq!(values, [7, 8, 9]);

        // A commit that lands half-written fails its checksum.
        let mut garbled = encode(99, &[10u64, 11, 12]);
        garbled[20] ^= 0xff;
        torn.write_at(SLOT_SPACING, &garbled).unwrap();
        torn.sync().unwrap();
        let (_, values) = DurableRecord::<_, 3>::open(handle.clone()).unwrap();
        assert_eq!(values, [7, 8, 9]);
    }

    #[test]
    fn a_record_with_no_intact_slot_is_refused() {
        let handle = MemStore::new(vec![0u8; RECORD_LEN as usize]);
        assert!(matches!(DurableRecord::<_, 3>::open(handle.clone()), Err(PadError::Corrupt(_))));
        // A record of a different shape is not accepted either.
        format(&mut handle.clone(), [1u64, 2]).unwrap();
        assert!(matches!(DurableRecord::<_, 3>::open(handle), Err(PadError::Corrupt(_))));
    }
}
