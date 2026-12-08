//! The one canonical binary form of operations and of block contents.
//! Fixed-width little-endian fields, no optional parts, no padding.

use crate::{EscrowId, Op, Round};

const TAG_PROPOSE: u8 = 1;
const TAG_ATTEST: u8 = 2;

const OP_TRANSFER: u8 = 1;
const OP_OPEN: u8 = 2;
const OP_RELEASE: u8 = 3;
const OP_REFUND: u8 = 4;
const OP_RESOLVE: u8 = 5;

/// One statement by the block's proposer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Entry {
    /// "This account asked me for this operation." First appearance of the
    /// operation in the log.
    Propose(Op),
    /// "The operation first proposed in block `round` at position `index`
    /// is one its sender asked me for too."
    Attest { round: Round, index: u32 },
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl Reader<'_> {
    fn take<const N: usize>(&mut self) -> Option<[u8; N]> {
        let chunk = self.bytes.get(self.at..self.at + N)?;
        self.at += N;
        chunk.try_into().ok()
    }

    fn u8(&mut self) -> Option<u8> {
        self.take::<1>().map(|b| b[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.take().map(u32::from_le_bytes)
    }

    fn u64(&mut self) -> Option<u64> {
        self.take().map(u64::from_le_bytes)
    }

    fn escrow_id(&mut self) -> Option<EscrowId> {
        Some(EscrowId { depositor: self.u32()?, nonce: self.u64()? })
    }

    fn op(&mut self) -> Option<Op> {
        Some(match self.u8()? {
            OP_TRANSFER => {
                Op::Transfer { from: self.u32()?, to: self.u32()?, amount: self.u64()?, fee: self.u64()?, nonce: self.u64()? }
            }
            OP_OPEN => Op::OpenEscrow {
                from: self.u32()?,
                beneficiary: self.u32()?,
                arbitrator: self.u32()?,
                amount: self.u64()?,
                fee: self.u64()?,
                expires_at_round: self.u64()?,
                nonce: self.u64()?,
            },
            OP_RELEASE => {
                Op::ReleaseEscrow { from: self.u32()?, escrow_id: self.escrow_id()?, fee: self.u64()?, nonce: self.u64()? }
            }
            OP_REFUND => {
                Op::RefundEscrow { from: self.u32()?, escrow_id: self.escrow_id()?, fee: self.u64()?, nonce: self.u64()? }
            }
            OP_RESOLVE => Op::ResolveEscrow {
                from: self.u32()?,
                escrow_id: self.escrow_id()?,
                beneficiary_amount: self.u64()?,
                fee: self.u64()?,
                nonce: self.u64()?,
            },
            _ => return None,
        })
    }
}

fn put_id(out: &mut Vec<u8>, id: EscrowId) {
    out.extend_from_slice(&id.depositor.to_le_bytes());
    out.extend_from_slice(&id.nonce.to_le_bytes());
}

impl Op {
    /// Append the canonical encoding.
    pub fn encode(&self, out: &mut Vec<u8>) {
        match *self {
            Op::Transfer { from, to, amount, fee, nonce } => {
                out.push(OP_TRANSFER);
                out.extend_from_slice(&from.to_le_bytes());
                out.extend_from_slice(&to.to_le_bytes());
                for v in [amount, fee, nonce] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            Op::OpenEscrow { from, beneficiary, arbitrator, amount, fee, expires_at_round, nonce } => {
                out.push(OP_OPEN);
                for v in [from, beneficiary, arbitrator] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
                for v in [amount, fee, expires_at_round, nonce] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            Op::ReleaseEscrow { from, escrow_id, fee, nonce } | Op::RefundEscrow { from, escrow_id, fee, nonce } => {
                out.push(if matches!(self, Op::ReleaseEscrow { .. }) { OP_RELEASE } else { OP_REFUND });
                out.extend_from_slice(&from.to_le_bytes());
                put_id(out, escrow_id);
                for v in [fee, nonce] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
            Op::ResolveEscrow { from, escrow_id, beneficiary_amount, fee, nonce } => {
                out.push(OP_RESOLVE);
                out.extend_from_slice(&from.to_le_bytes());
                put_id(out, escrow_id);
                for v in [beneficiary_amount, fee, nonce] {
                    out.extend_from_slice(&v.to_le_bytes());
                }
            }
        }
    }

    /// Decode one operation from the front of `bytes`. Returns it with the
    /// number of bytes it occupied.
    pub fn decode(bytes: &[u8]) -> Option<(Op, usize)> {
        let mut reader = Reader { bytes, at: 0 };
        let op = reader.op()?;
        Some((op, reader.at))
    }
}

pub fn encode_block(entries: &[Entry]) -> Vec<u8> {
    let mut out = Vec::with_capacity(entries.len() * 46);
    for entry in entries {
        match entry {
            Entry::Propose(op) => {
                out.push(TAG_PROPOSE);
                op.encode(&mut out);
            }
            Entry::Attest { round, index } => {
                out.push(TAG_ATTEST);
                out.extend_from_slice(&round.to_le_bytes());
                out.extend_from_slice(&index.to_le_bytes());
            }
        }
    }
    out
}

/// Decode at most `max_entries` entries. Decoding stops at the first byte
/// that does not start a well-formed entry, and what was read up to there
/// stands. A block is whatever its proposer sent, so this must never fail
/// and must give every validator the same answer.
pub fn decode_block(bytes: &[u8], max_entries: usize) -> Vec<Entry> {
    let mut reader = Reader { bytes, at: 0 };
    let mut entries = Vec::new();
    while entries.len() < max_entries {
        let entry = match reader.u8() {
            Some(TAG_PROPOSE) => reader.op().map(Entry::Propose),
            Some(TAG_ATTEST) => (|| Some(Entry::Attest { round: reader.u64()?, index: reader.u32()? }))(),
            _ => None,
        };
        match entry {
            Some(entry) => entries.push(entry),
            None => break,
        }
    }
    entries
}
