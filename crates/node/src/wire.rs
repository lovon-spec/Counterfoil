//! What travels inside channel frames.
//!
//! Every encoding here is fixed-width little-endian with explicit lengths,
//! and every decoder checks bounds and refuses trailing bytes: the input is
//! whatever a peer sent.
//!
//! # Which messages are encrypted
//!
//! The sender does not choose. [`msg_must_be_encrypted`] decides for
//! consensus messages, and a receiver drops a message that arrives in the
//! clear when it should not have.
//!
//! * `Echo` and `Ready` carry pairwise fingerprints. They are always
//!   encrypted: a fingerprint seen on the wire would leak information about
//!   the pair's key.
//! * `Init` and `Content` carry blocks. They are encrypted in v1, so ledger
//!   contents are not visible on the wire, at one pad byte per block byte
//!   and recipient.
//! * `Pull`, `Commit`, `Raise` and `Accept` carry a round number and nothing
//!   else. They are authenticated only, which saves their 13 bytes of pad.
//! * Client requests and notices are always encrypted.

use crate::state::MAX_CHECKPOINT_BYTES;
use itl_consensus::{Msg, Proposal, Round};
use itl_ledger::{Escrow, EscrowId, Notice, Op, Outcome, Reason};

/// Channel message types.
pub const MSG_CONSENSUS: u8 = 1;
/// Link bookkeeping: epochs and acknowledgements. See `link`.
pub const MSG_SYNC: u8 = 2;
pub const MSG_REQUEST: u8 = 3;
pub const MSG_NOTICE: u8 = 4;
/// State transfer: checkpoint queries, fingerprint offers and snapshot pulls.
pub const MSG_STATE: u8 = 5;

/// Largest block accepted in a proposal.
pub const MAX_BLOCK: usize = 1 << 20;

const INIT: u8 = 1;
const ECHO: u8 = 2;
const READY: u8 = 3;
const PULL: u8 = 4;
const CONTENT: u8 = 5;
const COMMIT: u8 = 6;
const RAISE: u8 = 7;
const ACCEPT: u8 = 8;

pub fn msg_must_be_encrypted(msg: &Msg) -> bool {
    matches!(msg, Msg::Init { .. } | Msg::Content { .. } | Msg::Echo { .. } | Msg::Ready { .. })
}

struct Reader<'a> {
    bytes: &'a [u8],
    at: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.at.checked_add(n)?;
        let chunk = self.bytes.get(self.at..end)?;
        self.at = end;
        Some(chunk)
    }

    fn u8(&mut self) -> Option<u8> {
        self.take(1).map(|b| b[0])
    }

    fn u32(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_le_bytes(b.try_into().expect("4 bytes")))
    }

    fn u64(&mut self) -> Option<u64> {
        self.take(8).map(|b| u64::from_le_bytes(b.try_into().expect("8 bytes")))
    }

    fn op(&mut self) -> Option<Op> {
        let (op, used) = Op::decode(&self.bytes[self.at..])?;
        self.at += used;
        Some(op)
    }

    fn finished(&self) -> bool {
        self.at == self.bytes.len()
    }
}

pub fn encode_msg(msg: &Msg) -> Vec<u8> {
    let mut out = Vec::new();
    let (tag, round) = match msg {
        Msg::Init { round, .. } => (INIT, round),
        Msg::Echo { round, .. } => (ECHO, round),
        Msg::Ready { round, .. } => (READY, round),
        Msg::Pull { round } => (PULL, round),
        Msg::Content { round, .. } => (CONTENT, round),
        Msg::Commit { round } => (COMMIT, round),
        Msg::Raise { round } => (RAISE, round),
        Msg::Accept { round } => (ACCEPT, round),
    };
    out.push(tag);
    out.extend_from_slice(&round.to_le_bytes());
    match msg {
        Msg::Init { proposal, .. } | Msg::Content { proposal, .. } => {
            out.extend_from_slice(&proposal.parent.to_le_bytes());
            out.extend_from_slice(&(proposal.block.len() as u32).to_le_bytes());
            out.extend_from_slice(&proposal.block);
        }
        Msg::Echo { fp, .. } | Msg::Ready { fp, .. } => out.extend_from_slice(fp),
        _ => {}
    }
    out
}

pub fn decode_msg(bytes: &[u8]) -> Option<Msg> {
    let mut r = Reader { bytes, at: 0 };
    let tag = r.u8()?;
    let round = r.u64()?;
    let msg = match tag {
        INIT | CONTENT => {
            let parent = r.u64()?;
            let len = r.u32()? as usize;
            if len > MAX_BLOCK {
                return None;
            }
            let proposal = Proposal { parent, block: r.take(len)?.to_vec() };
            if tag == INIT {
                Msg::Init { round, proposal }
            } else {
                Msg::Content { round, proposal }
            }
        }
        ECHO | READY => {
            let fp = r.take(16)?.try_into().expect("16 bytes");
            if tag == ECHO {
                Msg::Echo { round, fp }
            } else {
                Msg::Ready { round, fp }
            }
        }
        PULL => Msg::Pull { round },
        COMMIT => Msg::Commit { round },
        RAISE => Msg::Raise { round },
        ACCEPT => Msg::Accept { round },
        _ => return None,
    };
    r.finished().then_some(msg)
}

pub fn encode_op(op: &Op) -> Vec<u8> {
    let mut out = Vec::new();
    op.encode(&mut out);
    out
}

pub fn decode_op(bytes: &[u8]) -> Option<Op> {
    let mut r = Reader { bytes, at: 0 };
    let op = r.op()?;
    r.finished().then_some(op)
}

const RECEIPT: u8 = 1;
const CREDIT: u8 = 2;
const ESCROW_OPENED: u8 = 3;
const ESCROW_CLOSED: u8 = 4;
const EXPIRED: u8 = 5;

fn outcome_code(outcome: Outcome) -> u8 {
    match outcome {
        Outcome::Applied => 0,
        Outcome::InsufficientFunds => 1,
        Outcome::CannotPayFee => 2,
        Outcome::Rejected(Reason::InvalidParameters) => 3,
        Outcome::Rejected(Reason::NoSuchEscrow) => 4,
        Outcome::Rejected(Reason::NotAuthorized) => 5,
        Outcome::Rejected(Reason::NotExpired) => 6,
        Outcome::Rejected(Reason::AmountExceedsEscrow) => 7,
    }
}

fn outcome_from(code: u8) -> Option<Outcome> {
    Some(match code {
        0 => Outcome::Applied,
        1 => Outcome::InsufficientFunds,
        2 => Outcome::CannotPayFee,
        3 => Outcome::Rejected(Reason::InvalidParameters),
        4 => Outcome::Rejected(Reason::NoSuchEscrow),
        5 => Outcome::Rejected(Reason::NotAuthorized),
        6 => Outcome::Rejected(Reason::NotExpired),
        7 => Outcome::Rejected(Reason::AmountExceedsEscrow),
        _ => return None,
    })
}

fn put_id(out: &mut Vec<u8>, id: EscrowId) {
    out.extend_from_slice(&id.depositor.to_le_bytes());
    out.extend_from_slice(&id.nonce.to_le_bytes());
}

fn read_id(r: &mut Reader) -> Option<EscrowId> {
    Some(EscrowId { depositor: r.u32()?, nonce: r.u64()? })
}

pub fn encode_notice(notice: &Notice) -> Vec<u8> {
    let mut out = Vec::new();
    match notice {
        Notice::Receipt { op, outcome, round } => {
            out.push(RECEIPT);
            op.encode(&mut out);
            out.push(outcome_code(*outcome));
            out.extend_from_slice(&round.to_le_bytes());
        }
        Notice::Credit { op, round } => {
            out.push(CREDIT);
            op.encode(&mut out);
            out.extend_from_slice(&round.to_le_bytes());
        }
        Notice::EscrowOpened { id, escrow, round } => {
            out.push(ESCROW_OPENED);
            put_id(&mut out, *id);
            for party in [escrow.depositor, escrow.beneficiary, escrow.arbitrator] {
                out.extend_from_slice(&party.to_le_bytes());
            }
            for v in [escrow.amount, escrow.expires_at_round, *round] {
                out.extend_from_slice(&v.to_le_bytes());
            }
        }
        Notice::EscrowClosed { id, to_beneficiary, to_depositor, by, round } => {
            out.push(ESCROW_CLOSED);
            put_id(&mut out, *id);
            out.extend_from_slice(&to_beneficiary.to_le_bytes());
            out.extend_from_slice(&to_depositor.to_le_bytes());
            out.extend_from_slice(&by.to_le_bytes());
            out.extend_from_slice(&round.to_le_bytes());
        }
        Notice::Expired { op } => {
            out.push(EXPIRED);
            op.encode(&mut out);
        }
    }
    out
}

pub fn decode_notice(bytes: &[u8]) -> Option<Notice> {
    let mut r = Reader { bytes, at: 0 };
    let notice = match r.u8()? {
        RECEIPT => Notice::Receipt { op: r.op()?, outcome: outcome_from(r.u8()?)?, round: r.u64()? },
        CREDIT => Notice::Credit { op: r.op()?, round: r.u64()? },
        ESCROW_OPENED => {
            let id = read_id(&mut r)?;
            let (depositor, beneficiary, arbitrator) = (r.u32()?, r.u32()?, r.u32()?);
            let (amount, expires_at_round, round) = (r.u64()?, r.u64()?, r.u64()?);
            Notice::EscrowOpened { id, escrow: Escrow { depositor, beneficiary, arbitrator, amount, expires_at_round }, round }
        }
        ESCROW_CLOSED => Notice::EscrowClosed {
            id: read_id(&mut r)?,
            to_beneficiary: r.u64()?,
            to_depositor: r.u64()?,
            by: r.u32()?,
            round: r.u64()?,
        },
        EXPIRED => Notice::Expired { op: r.op()? },
        _ => return None,
    };
    r.finished().then_some(notice)
}

// ---------------------------------------------------------------------------
// State transfer (checkpoints)
// ---------------------------------------------------------------------------

const STATE_QUERY: u8 = 1;
const STATE_OFFER: u8 = 2;
const STATE_PULL: u8 = 3;
const STATE_DATA: u8 = 4;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StateMsg {
    /// Ask a peer for checkpoint offers strictly above `after_round`.
    Query { after_round: Round },
    /// Offer a checkpoint at `(round, height)` with pairwise fingerprint `fp`.
    Offer { round: Round, height: u64, fp: [u8; 16] },
    /// Request the full canonical ledger snapshot for `round`.
    Pull { round: Round },
    /// Full canonical ledger snapshot in answer to `Pull`.
    Data { round: Round, height: u64, data: Vec<u8> },
}

/// `Offer` carries a pairwise fingerprint and `Data` carries ledger state, so
/// both must travel encrypted. `Query` and `Pull` carry only a round number
/// and travel authenticated only.
pub fn state_msg_must_be_encrypted(msg: &StateMsg) -> bool {
    matches!(msg, StateMsg::Offer { .. } | StateMsg::Data { .. })
}

pub fn encode_state_msg(msg: &StateMsg) -> Vec<u8> {
    let mut out = Vec::new();
    match msg {
        StateMsg::Query { after_round } => {
            out.push(STATE_QUERY);
            out.extend_from_slice(&after_round.to_le_bytes());
        }
        StateMsg::Offer { round, height, fp } => {
            out.push(STATE_OFFER);
            out.extend_from_slice(&round.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.extend_from_slice(fp);
        }
        StateMsg::Pull { round } => {
            out.push(STATE_PULL);
            out.extend_from_slice(&round.to_le_bytes());
        }
        StateMsg::Data { round, height, data } => {
            out.push(STATE_DATA);
            out.extend_from_slice(&round.to_le_bytes());
            out.extend_from_slice(&height.to_le_bytes());
            out.extend_from_slice(&(data.len() as u32).to_le_bytes());
            out.extend_from_slice(data);
        }
    }
    out
}

pub fn decode_state_msg(bytes: &[u8]) -> Option<StateMsg> {
    let mut r = Reader { bytes, at: 0 };
    let msg = match r.u8()? {
        STATE_QUERY => StateMsg::Query { after_round: r.u64()? },
        STATE_OFFER => {
            let round = r.u64()?;
            let height = r.u64()?;
            let fp = r.take(16)?.try_into().expect("16 bytes");
            StateMsg::Offer { round, height, fp }
        }
        STATE_PULL => StateMsg::Pull { round: r.u64()? },
        STATE_DATA => {
            let round = r.u64()?;
            let height = r.u64()?;
            let len = r.u32()? as usize;
            if len > MAX_CHECKPOINT_BYTES {
                return None;
            }
            let data = r.take(len)?.to_vec();
            StateMsg::Data { round, height, data }
        }
        _ => return None,
    };
    r.finished().then_some(msg)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ops() -> Vec<Op> {
        let id = EscrowId { depositor: 7, nonce: 9 };
        vec![
            Op::Transfer { from: 1, to: 2, amount: 3, fee: 4, nonce: 5 },
            Op::OpenEscrow { from: 1, beneficiary: 2, arbitrator: 3, amount: u64::MAX, fee: 5, expires_at_round: 6, nonce: 7 },
            Op::ReleaseEscrow { from: 1, escrow_id: id, fee: 2, nonce: 3 },
            Op::RefundEscrow { from: 1, escrow_id: id, fee: 2, nonce: 3 },
            Op::ResolveEscrow { from: 1, escrow_id: id, beneficiary_amount: 8, fee: 2, nonce: 3 },
        ]
    }

    /// Every proper prefix and every extension by one byte must be refused.
    fn strict<T: PartialEq + std::fmt::Debug>(bytes: &[u8], decode: impl Fn(&[u8]) -> Option<T>, value: &T) {
        assert_eq!(decode(bytes).as_ref(), Some(value));
        for cut in 0..bytes.len() {
            assert_eq!(decode(&bytes[..cut]), None, "prefix of {cut} bytes accepted for {value:?}");
        }
        let mut longer = bytes.to_vec();
        longer.push(0);
        assert_eq!(decode(&longer), None, "trailing byte accepted for {value:?}");
    }

    #[test]
    fn consensus_messages_round_trip_strictly() {
        let proposal = Proposal { parent: 41, block: b"some block".to_vec() };
        let msgs = [
            Msg::Init { round: 42, proposal: proposal.clone() },
            Msg::Init { round: 1, proposal: Proposal { parent: 0, block: Vec::new() } },
            Msg::Echo { round: 42, fp: [7; 16] },
            Msg::Ready { round: u64::MAX, fp: [9; 16] },
            Msg::Pull { round: 3 },
            Msg::Content { round: 42, proposal },
            Msg::Commit { round: 4 },
            Msg::Raise { round: 5 },
            Msg::Accept { round: 6 },
        ];
        for msg in &msgs {
            strict(&encode_msg(msg), decode_msg, msg);
        }
        assert_eq!(decode_msg(&[99, 0, 0, 0, 0, 0, 0, 0, 0]), None, "unknown type");
        // A block length that lies about what follows, or exceeds the limit.
        let mut lying = encode_msg(&msgs[0]);
        lying[17] = 200;
        assert_eq!(decode_msg(&lying), None);
        let mut huge = encode_msg(&msgs[1]);
        huge[17..21].copy_from_slice(&(MAX_BLOCK as u32 + 1).to_le_bytes());
        assert_eq!(decode_msg(&huge), None);
    }

    #[test]
    fn only_round_number_messages_may_travel_in_the_clear() {
        let proposal = Proposal { parent: 0, block: vec![1] };
        for msg in [
            Msg::Init { round: 1, proposal: proposal.clone() },
            Msg::Content { round: 1, proposal },
            Msg::Echo { round: 1, fp: [0; 16] },
            Msg::Ready { round: 1, fp: [0; 16] },
        ] {
            assert!(msg_must_be_encrypted(&msg), "{msg:?}");
        }
        for msg in [Msg::Pull { round: 1 }, Msg::Commit { round: 1 }, Msg::Raise { round: 1 }, Msg::Accept { round: 1 }] {
            assert!(!msg_must_be_encrypted(&msg), "{msg:?}");
        }
    }

    #[test]
    fn requests_and_notices_round_trip_strictly() {
        for op in ops() {
            strict(&encode_op(&op), decode_op, &op);
        }
        let id = EscrowId { depositor: 7, nonce: 9 };
        let escrow = Escrow { depositor: 7, beneficiary: 8, arbitrator: 9, amount: 300, expires_at_round: 0 };
        let mut notices = vec![
            Notice::EscrowOpened { id, escrow, round: 12 },
            Notice::EscrowClosed { id, to_beneficiary: 120, to_depositor: 180, by: 9, round: 13 },
        ];
        for op in ops() {
            notices.push(Notice::Credit { op, round: 3 });
            notices.push(Notice::Expired { op });
            for code in 0..8 {
                notices.push(Notice::Receipt { op, outcome: outcome_from(code).unwrap(), round: 77 });
            }
        }
        for notice in &notices {
            strict(&encode_notice(notice), decode_notice, notice);
        }
        assert_eq!(outcome_from(8), None);
        assert_eq!(decode_notice(&[9]), None);
    }

    #[test]
    fn state_messages_round_trip_strictly_and_enforce_encryption() {
        let msgs = [
            StateMsg::Query { after_round: 0 },
            StateMsg::Query { after_round: 128 },
            StateMsg::Offer { round: 64, height: 12, fp: [5; 16] },
            StateMsg::Pull { round: 64 },
            StateMsg::Data { round: 64, height: 12, data: b"snapshot-bytes".to_vec() },
        ];
        for msg in &msgs {
            strict(&encode_state_msg(msg), decode_state_msg, msg);
        }
        assert!(!state_msg_must_be_encrypted(&msgs[0]));
        assert!(state_msg_must_be_encrypted(&msgs[2]));
        assert!(!state_msg_must_be_encrypted(&msgs[3]));
        assert!(state_msg_must_be_encrypted(&msgs[4]));
        assert_eq!(decode_state_msg(&[99, 0, 0, 0, 0, 0, 0, 0, 0]), None);
    }
}
