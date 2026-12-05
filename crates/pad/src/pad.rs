//! One direction of pad material, as seen by its sender ([`TxPad`]) and its
//! receiver ([`RxPad`]).
//!
//! # Durable state and what it promises
//!
//! Sender record: `[seq_reserved, enc_reserved, key_epoch, seq_clean, enc_clean]`
//!
//! * every mask ever used has an index below `seq_reserved`, and every pad
//!   byte ever used has an offset below `enc_reserved`;
//! * everything below `seq_clean` and `enc_clean` is durably erased.
//!
//! Receiver record: `[seq_ceiling, key_epoch, seq_clean, enc_clean]`
//!
//! * every sequence number ever accepted is below `seq_ceiling`.
//!
//! On opening, the sender resumes at the reserved marks and the receiver at
//! the ceiling. Whatever lay between the true position and those marks is
//! burned. The two sides then disagree about where the sender is, which the
//! channel's hello exchange repairs.

use crate::record::{self, DurableRecord};
use crate::store::{zero_range, BlockStore};
use crate::PadError;
use itl_primitives::wipe::SecretBytes;

/// Bytes per one-time mask and per hash key: one element of GF(2^127 - 1).
pub const ELEMENT_LEN: u64 = 16;

#[derive(Clone, Copy, Debug)]
pub struct PadConfig {
    /// Sequence numbers reserved per durable cursor update. **Both ends of a
    /// relationship must use the same value.** A restarting sender skips this
    /// many extra sequence numbers so that it lands at or beyond the ceiling
    /// its receiver may have recorded, which is what lets its first frame
    /// through after both ends have crashed.
    pub seq_chunk: u64,
    /// Encryption pad bytes reserved per durable cursor update.
    pub enc_chunk: u64,
}

impl Default for PadConfig {
    fn default() -> Self {
        Self { seq_chunk: 256, enc_chunk: 64 * 1024 }
    }
}

/// The four stores that make up one direction at one endpoint.
pub struct DirStores<S> {
    pub cursor: S,
    pub keys: S,
    pub masks: S,
    pub enc: S,
}

/// What is left of a direction's material. Safe to log and export.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Inventory {
    pub masks_left: u64,
    pub enc_bytes_left: u64,
    pub keys_left: u64,
}

struct Regions<S> {
    keys: S,
    masks: S,
    enc: S,
    mask_count: u64,
    enc_len: u64,
    key_count: u64,
}

impl<S: BlockStore> Regions<S> {
    fn new(keys: S, masks: S, enc: S) -> Result<Self, PadError> {
        if !keys.len().is_multiple_of(ELEMENT_LEN) || !masks.len().is_multiple_of(ELEMENT_LEN) || keys.is_empty() {
            return Err(PadError::Corrupt("key or mask region has an invalid size"));
        }
        let (mask_count, enc_len, key_count) = (masks.len() / ELEMENT_LEN, enc.len(), keys.len() / ELEMENT_LEN);
        Ok(Self { keys, masks, enc, mask_count, enc_len, key_count })
    }

    fn read_element(store: &mut S, index: u64) -> Result<SecretBytes, PadError> {
        let mut buf = SecretBytes::zeroed(ELEMENT_LEN as usize);
        store.read_at(index * ELEMENT_LEN, &mut buf)?;
        Ok(buf)
    }

    fn read_enc(&mut self, offset: u64, len: u64) -> Result<SecretBytes, PadError> {
        let mut buf = SecretBytes::zeroed(len as usize);
        self.enc.read_at(offset, &mut buf)?;
        // Sixteen or more zero bytes are an erased region, not pad: uniform
        // bytes look like this with probability 2^-128. Using them would
        // send plaintext.
        if len >= 16 && buf.iter().all(|&b| b == 0) {
            return Err(PadError::Corrupt("encryption pad is erased"));
        }
        Ok(buf)
    }

    fn erase_masks(&mut self, from: u64, to: u64) -> Result<(), PadError> {
        Ok(zero_range(&mut self.masks, from * ELEMENT_LEN, (to - from) * ELEMENT_LEN)?)
    }

    fn erase_keys(&mut self, from: u64, to: u64) -> Result<(), PadError> {
        Ok(zero_range(&mut self.keys, from * ELEMENT_LEN, (to - from) * ELEMENT_LEN)?)
    }

    fn erase_enc(&mut self, from: u64, to: u64) -> Result<(), PadError> {
        Ok(zero_range(&mut self.enc, from, to - from)?)
    }

    fn sync_all(&mut self) -> Result<(), PadError> {
        self.masks.sync()?;
        self.enc.sync()?;
        self.keys.sync()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Sender
// ---------------------------------------------------------------------------

/// Key material granted for one outgoing frame.
pub struct TxGrant {
    pub seq: u64,
    pub key_epoch: u32,
    pub mask: SecretBytes,
    pub enc_offset: u64,
    pub enc_pad: SecretBytes,
}

pub struct TxPad<S: BlockStore> {
    record: DurableRecord<S, 5>,
    regions: Regions<S>,
    cfg: PadConfig,
    next_seq: u64,
    next_enc: u64,
    seq_reserved: u64,
    enc_reserved: u64,
    epoch: u64,
    key: SecretBytes,
}

impl<S: BlockStore> TxPad<S> {
    /// Write the initial cursor record for a freshly provisioned direction.
    pub fn format_cursor(cursor: &mut S) -> Result<(), PadError> {
        Ok(record::format(cursor, [0u64; 5])?)
    }

    pub fn open(stores: DirStores<S>, cfg: PadConfig) -> Result<Self, PadError> {
        let mut regions = Regions::new(stores.keys, stores.masks, stores.enc)?;
        let (mut record, [seq_reserved, enc_reserved, epoch, seq_clean, enc_clean]) =
            DurableRecord::open(stores.cursor)?;
        if seq_reserved > regions.mask_count
            || enc_reserved > regions.enc_len
            || epoch >= regions.key_count
            || seq_clean > seq_reserved
            || enc_clean > enc_reserved
        {
            return Err(PadError::Corrupt("sender cursor is out of range"));
        }
        // Resume one chunk past the reserved mark. The receiver's durable
        // ceiling is at most one chunk above the last frame it accepted, so
        // this is at or beyond anything it will reject as a replay.
        // A direction that has never reserved anything has nothing to skip.
        let margin = if seq_reserved == 0 { 0 } else { cfg.seq_chunk };
        let seq_reserved = seq_reserved.saturating_add(margin).min(regions.mask_count);
        record.commit([seq_reserved, enc_reserved, epoch, seq_clean, enc_clean])?;
        // Anything below the reserved marks may have been used before a
        // crash. Finish erasing it, then record that it is clean.
        regions.erase_masks(seq_clean, seq_reserved)?;
        regions.erase_enc(enc_clean, enc_reserved)?;
        regions.erase_keys(0, epoch)?;
        regions.sync_all()?;
        record.commit([seq_reserved, enc_reserved, epoch, seq_reserved, enc_reserved])?;
        let key = Regions::read_element(&mut regions.keys, epoch)?;
        Ok(Self {
            record,
            regions,
            cfg,
            next_seq: seq_reserved,
            next_enc: enc_reserved,
            seq_reserved,
            enc_reserved,
            epoch,
            key,
        })
    }

    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn key_epoch(&self) -> u32 {
        self.epoch as u32
    }

    /// The hash key of the current epoch.
    pub fn key(&self) -> &[u8] {
        &self.key
    }

    pub fn inventory(&self) -> Inventory {
        Inventory {
            masks_left: self.regions.mask_count - self.next_seq.min(self.regions.mask_count),
            enc_bytes_left: self.regions.enc_len - self.next_enc,
            keys_left: self.regions.key_count - self.epoch - 1,
        }
    }

    /// Take one mask and `enc_len` bytes of encryption pad for one frame.
    ///
    /// Fails with [`PadError::Exhausted`], consuming nothing, if either
    /// region cannot cover the request.
    pub fn take(&mut self, enc_len: u64) -> Result<TxGrant, PadError> {
        let enc_end = self.next_enc.checked_add(enc_len).ok_or(PadError::Exhausted)?;
        if self.next_seq >= self.regions.mask_count || enc_end > self.regions.enc_len {
            return Err(PadError::Exhausted);
        }
        if self.next_seq + 1 > self.seq_reserved || enc_end > self.enc_reserved {
            self.reserve(enc_end)?;
        }
        let (seq, enc_offset) = (self.next_seq, self.next_enc);
        let mask = Regions::read_element(&mut self.regions.masks, seq)?;
        let enc_pad = self.regions.read_enc(enc_offset, enc_len)?;
        // Advance before erasing: if the erase fails the grant is never
        // returned, and the material is burned rather than offered again.
        self.next_seq = seq + 1;
        self.next_enc = enc_end;
        self.regions.erase_masks(seq, seq + 1)?;
        self.regions.erase_enc(enc_offset, enc_end)?;
        Ok(TxGrant { seq, key_epoch: self.epoch as u32, mask, enc_offset, enc_pad })
    }

    /// Durably reserve the next chunk. Nothing in the chunk is used until
    /// this has returned.
    fn reserve(&mut self, enc_end: u64) -> Result<(), PadError> {
        self.regions.sync_all()?;
        let seq_reserved =
            (self.next_seq + 1).saturating_add(self.cfg.seq_chunk).min(self.regions.mask_count).max(self.seq_reserved);
        let enc_reserved =
            enc_end.saturating_add(self.cfg.enc_chunk).min(self.regions.enc_len).max(self.enc_reserved);
        self.record.commit([seq_reserved, enc_reserved, self.epoch, self.next_seq, self.next_enc])?;
        self.seq_reserved = seq_reserved;
        self.enc_reserved = enc_reserved;
        Ok(())
    }

    /// Make every erasure so far durable and record it. Erasures otherwise
    /// reach the medium with the next cursor update, up to a chunk later.
    pub fn flush(&mut self) -> Result<(), PadError> {
        self.regions.sync_all()?;
        self.record.commit([
            self.seq_reserved,
            self.enc_reserved,
            self.epoch,
            self.next_seq.min(self.seq_reserved),
            self.next_enc.min(self.enc_reserved),
        ])?;
        Ok(())
    }

    /// Abandon every sequence number below `seq`. Used when the receiver
    /// reports that it will not accept them.
    pub fn skip_to(&mut self, seq: u64) -> Result<(), PadError> {
        let target = seq.min(self.regions.mask_count);
        if target <= self.next_seq {
            return Ok(());
        }
        if target > self.seq_reserved {
            // The skipped masks are about to be erased. Move the durable mark
            // past them first, or a restart would resume inside the erased
            // range and hand out a zeroed mask.
            self.regions.sync_all()?;
            self.record.commit([target, self.enc_reserved, self.epoch, self.next_seq, self.next_enc])?;
            self.seq_reserved = target;
        }
        let from = self.next_seq;
        self.next_seq = target;
        self.regions.erase_masks(from, target)
    }

    /// Switch to the next hash key and erase the old one.
    pub fn rotate_key(&mut self) -> Result<(), PadError> {
        let epoch = self.epoch + 1;
        if epoch >= self.regions.key_count {
            return Err(PadError::Exhausted);
        }
        let key = Regions::read_element(&mut self.regions.keys, epoch)?;
        self.regions.sync_all()?;
        self.record.commit([
            self.seq_reserved,
            self.enc_reserved,
            epoch,
            self.next_seq.min(self.seq_reserved),
            self.next_enc.min(self.enc_reserved),
        ])?;
        self.epoch = epoch;
        self.key = key;
        self.regions.erase_keys(0, epoch)?;
        self.regions.keys.sync()?;
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// Receiver
// ---------------------------------------------------------------------------

pub struct RxPad<S: BlockStore> {
    record: DurableRecord<S, 4>,
    regions: Regions<S>,
    cfg: PadConfig,
    /// The lowest sequence number still acceptable. Acceptance is strictly
    /// increasing: a frame that arrives after a later one is rejected.
    next_seq: u64,
    ceiling: u64,
    epoch: u64,
    /// Encryption pad below this offset belongs to frames that were accepted
    /// or can no longer be accepted, and has been erased.
    enc_dead: u64,
    /// Set until the first encrypted frame after opening. A power loss may
    /// have undone erasures of pad whose extent this side no longer knows.
    recovering: bool,
    key: SecretBytes,
}

impl<S: BlockStore> RxPad<S> {
    /// Write the initial cursor record for a freshly provisioned direction.
    pub fn format_cursor(cursor: &mut S) -> Result<(), PadError> {
        Ok(record::format(cursor, [0u64; 4])?)
    }

    pub fn open(stores: DirStores<S>, cfg: PadConfig) -> Result<Self, PadError> {
        let mut regions = Regions::new(stores.keys, stores.masks, stores.enc)?;
        let (mut record, [ceiling, epoch, seq_clean, enc_clean]) = DurableRecord::open(stores.cursor)?;
        if ceiling > regions.mask_count
            || epoch >= regions.key_count
            || seq_clean > ceiling
            || enc_clean > regions.enc_len
        {
            return Err(PadError::Corrupt("receiver cursor is out of range"));
        }
        regions.erase_masks(seq_clean, ceiling)?;
        regions.erase_keys(0, epoch)?;
        regions.sync_all()?;
        record.commit([ceiling, epoch, ceiling, enc_clean])?;
        let key = Regions::read_element(&mut regions.keys, epoch)?;
        Ok(Self { record, regions, cfg, next_seq: ceiling, ceiling, epoch, enc_dead: enc_clean, recovering: true, key })
    }

    /// The lowest sequence number this side will still accept.
    pub fn next_seq(&self) -> u64 {
        self.next_seq
    }

    pub fn key_epoch(&self) -> u32 {
        self.epoch as u32
    }

    pub fn inventory(&self) -> Inventory {
        Inventory {
            masks_left: self.regions.mask_count - self.next_seq,
            enc_bytes_left: self.regions.enc_len - self.enc_dead,
            keys_left: self.regions.key_count - self.epoch - 1,
        }
    }

    /// Make every erasure so far durable and record it.
    pub fn flush(&mut self) -> Result<(), PadError> {
        self.regions.sync_all()?;
        self.record.commit([self.ceiling, self.epoch, self.next_seq.min(self.ceiling), self.enc_dead])?;
        Ok(())
    }

    fn check(&self, epoch: u32, seq: u64) -> Result<(), PadError> {
        let epoch = epoch as u64;
        if (epoch != self.epoch && epoch != self.epoch + 1) || epoch >= self.regions.key_count {
            return Err(PadError::BadEpoch);
        }
        if seq < self.next_seq {
            return Err(PadError::Replay);
        }
        if seq >= self.regions.mask_count {
            return Err(PadError::OutOfRange);
        }
        Ok(())
    }

    /// Fetch the hash key and mask needed to verify a frame. Changes nothing:
    /// a frame that fails verification costs the receiver no key material.
    pub fn peek(&mut self, epoch: u32, seq: u64) -> Result<(SecretBytes, SecretBytes), PadError> {
        self.check(epoch, seq)?;
        let key = Regions::read_element(&mut self.regions.keys, epoch as u64)?;
        let mask = Regions::read_element(&mut self.regions.masks, seq)?;
        Ok((key, mask))
    }

    /// Commit to a frame whose tag has been verified. Burns its sequence
    /// number and every earlier one, and returns the pad for its body if it
    /// is encrypted (`enc` is the offset and length the frame names).
    pub fn accept(&mut self, epoch: u32, seq: u64, enc: Option<(u64, u64)>) -> Result<Option<SecretBytes>, PadError> {
        self.check(epoch, seq)?;
        let epoch = epoch as u64;
        if seq + 1 > self.ceiling || epoch != self.epoch {
            // Raise the ceiling durably before the frame takes effect.
            self.regions.sync_all()?;
            let ceiling = (seq + 1).saturating_add(self.cfg.seq_chunk).min(self.regions.mask_count).max(self.ceiling);
            self.record.commit([ceiling, epoch, self.next_seq.min(ceiling), self.enc_dead])?;
            self.ceiling = ceiling;
        }
        let from = self.next_seq;
        self.next_seq = seq + 1;
        self.regions.erase_masks(from, seq + 1)?;
        if epoch != self.epoch {
            self.key = Regions::read_element(&mut self.regions.keys, epoch)?;
            self.epoch = epoch;
            self.regions.erase_keys(0, epoch)?;
        }

        let Some((offset, len)) = enc else { return Ok(None) };
        let end = offset.checked_add(len).ok_or(PadError::BadEncRange)?;
        if offset < self.enc_dead {
            return Err(PadError::BadEncRange);
        }
        if end > self.regions.enc_len {
            return Err(PadError::OutOfRange);
        }
        let pad = self.regions.read_enc(offset, len)?;
        // The sender consumes pad front to back, so everything below this
        // frame's end belongs to this frame or to frames now abandoned.
        let dead = self.enc_dead;
        self.enc_dead = end;
        self.regions.erase_enc(dead, end)?;
        if self.recovering {
            // This erase reaches back to the last durable mark and so covers
            // whatever a power loss left behind. Make it stick at once.
            self.recovering = false;
            self.regions.enc.sync()?;
        }
        Ok(Some(pad))
    }
}
