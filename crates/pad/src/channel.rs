//! The pairwise channel: every frame is Wegman-Carter authenticated, and
//! confidential frames are one-time-pad encrypted.
//!
//! # Frame format
//!
//! ```text
//! offset  size  field
//!      0     1  version (1)
//!      1     1  flags (bit 0: body is encrypted)
//!      2     1  message type (0 is reserved for the hello)
//!      3     1  reserved, zero
//!      4     4  sender id
//!      8     4  receiver id
//!     12     4  key epoch
//!     16     8  sequence number (selects the one-time mask)
//!     24     8  offset of the body's pad in the encryption region
//!     32     4  body length
//!     36     n  body
//!   36+n    16  tag over bytes [0, 36+n)
//! ```
//!
//! All integers are little-endian. The tag covers the whole header, so it
//! binds sender, receiver, direction (the two directions use separate keys
//! and masks), sequence number, message type and version. The body is
//! encrypted before it is authenticated.
//!
//! # Pad cost
//!
//! Every frame, of any type, costs 16 bytes of mask. An encrypted frame also
//! costs one pad byte per body byte. Nothing else consumes pad. A frame that
//! fails verification costs the receiver nothing.
//!
//! # Replay and reordering
//!
//! Sequence numbers must strictly increase. A frame that arrives after a
//! later one is rejected like a replay, and the layer above retransmits it
//! under a new sequence number. An adversary who can reorder can also drop,
//! so nothing is lost by this, and the receiver needs no window state.
//!
//! # Forgery attempts
//!
//! A network attacker can inject garbage at will, so failed verifications
//! must not close the channel. Each failure rules out at most `L` hash keys,
//! where `L` is the frame's block count. The channel counts failures and
//! asks the sender to rotate the hash key once the count passes
//! [`ChannelConfig::rotate_after_failures`]. With the defaults (frames up to
//! 16 MiB, 2^40 failures) an attempt still succeeds with probability below
//! 2^-66.

use crate::pad::{Inventory, RxPad, TxPad};
use crate::store::BlockStore;
use crate::PadError;
use itl_primitives::mac::{self, MacKey};
use itl_primitives::{otp, Field, Fp127};
use std::fmt;

pub const VERSION: u8 = 1;
pub const HEADER_LEN: usize = 36;
pub const TAG_LEN: usize = 16;
/// Message type of the hello, which carries channel state and no user data.
pub const MSG_HELLO: u8 = 0;

const FLAG_ENCRYPTED: u8 = 1;
const HELLO_LEN: usize = 12;

#[derive(Clone, Copy, Debug)]
pub struct ChannelConfig {
    /// Largest accepted body, in bytes.
    pub max_body: usize,
    /// Failed verifications after which a key rotation is requested.
    pub rotate_after_failures: u64,
}

impl Default for ChannelConfig {
    fn default() -> Self {
        Self { max_body: 1 << 24, rotate_after_failures: 1 << 40 }
    }
}

#[derive(Debug)]
pub enum ChannelError {
    Pad(PadError),
    /// The frame is not well-formed for this protocol version.
    Malformed,
    UnsupportedVersion,
    /// The frame names a different sender or receiver.
    WrongChannel,
    BodyTooLarge,
    /// Message type 0 is reserved.
    ReservedType,
    /// The tag does not verify.
    BadTag,
    /// The sequence number was already accepted or passed over.
    Replay,
}

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ChannelError {}

impl From<PadError> for ChannelError {
    fn from(e: PadError) -> Self {
        match e {
            PadError::Replay => ChannelError::Replay,
            other => ChannelError::Pad(other),
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Incoming {
    Data {
        msg_type: u8,
        body: Vec<u8>,
        /// Whether the body travelled encrypted.
        encrypted: bool,
    },
    /// The peer reported its receive state. Already applied.
    Hello,
}

/// Pad consumed by one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PadCost {
    pub mask_bytes: u64,
    pub enc_bytes: u64,
}

pub const fn pad_cost(body_len: usize, encrypt: bool) -> PadCost {
    PadCost { mask_bytes: TAG_LEN as u64, enc_bytes: if encrypt { body_len as u64 } else { 0 } }
}

struct Header {
    version: u8,
    flags: u8,
    msg_type: u8,
    reserved: u8,
    sender: u32,
    receiver: u32,
    key_epoch: u32,
    seq: u64,
    enc_offset: u64,
    body_len: u32,
}

impl Header {
    fn write(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[self.version, self.flags, self.msg_type, self.reserved]);
        out.extend_from_slice(&self.sender.to_le_bytes());
        out.extend_from_slice(&self.receiver.to_le_bytes());
        out.extend_from_slice(&self.key_epoch.to_le_bytes());
        out.extend_from_slice(&self.seq.to_le_bytes());
        out.extend_from_slice(&self.enc_offset.to_le_bytes());
        out.extend_from_slice(&self.body_len.to_le_bytes());
    }

    fn parse(b: &[u8]) -> Self {
        let u32_at = |i: usize| u32::from_le_bytes(b[i..i + 4].try_into().expect("4 bytes"));
        let u64_at = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().expect("8 bytes"));
        Self {
            version: b[0],
            flags: b[1],
            msg_type: b[2],
            reserved: b[3],
            sender: u32_at(4),
            receiver: u32_at(8),
            key_epoch: u32_at(12),
            seq: u64_at(16),
            enc_offset: u64_at(24),
            body_len: u32_at(32),
        }
    }
}

/// Parse a stored key or mask. Provisioning never stores zero, so a zero
/// here means the slot was erased and must not be used: a zero mask would
/// publish the bare hash, and a zero key makes every hash zero.
fn stored_element(bytes: &[u8]) -> Result<Fp127, PadError> {
    match Fp127::from_canonical_bytes(bytes) {
        Some(x) if !x.is_zero() => Ok(x),
        _ => Err(PadError::Corrupt("erased or invalid key material")),
    }
}

/// One endpoint of a pairwise relationship.
pub struct Channel<S: BlockStore> {
    local: u32,
    peer: u32,
    tx: TxPad<S>,
    rx: RxPad<S>,
    cfg: ChannelConfig,
    auth_failures: u64,
    /// A hello from the peer has been processed on the current connection.
    established: bool,
    /// The answering hello of the current connection has been produced.
    replied: bool,
    /// The opening hello, kept until the peer has answered one.
    opening_hello: Option<Vec<u8>>,
}

impl<S: BlockStore> Channel<S> {
    pub fn new(local: u32, peer: u32, tx: TxPad<S>, rx: RxPad<S>, cfg: ChannelConfig) -> Self {
        Self { local, peer, tx, rx, cfg, auth_failures: 0, established: false, replied: false, opening_hello: None }
    }

    pub fn max_body(&self) -> usize {
        self.cfg.max_body
    }

    /// Begin a new connection and return the hello to send first.
    ///
    /// # Connection establishment
    ///
    /// Each end sends a hello when the connection opens, and answers the
    /// first valid hello it receives with one more. An end is established
    /// once it has processed a hello from its peer, and should send data
    /// only then.
    ///
    /// The second hello is what makes this work when only one end has
    /// restarted. The end that stayed up is still sending below the other's
    /// receive floor, so its opening hello is rejected as a replay. It
    /// learns the floor from the restarted end's hello, and its answer,
    /// sent after it has skipped ahead, gets through.
    ///
    /// The opening hello is the only frame sent before the peer has proven
    /// anything, so it must not cost a mask per connection: anyone can open
    /// connections. The same frame is therefore reused, at the cost of one
    /// mask, until a frame from the peer has been accepted. Resending an
    /// identical frame is not a reuse of its mask.
    pub fn connect(&mut self) -> Result<Vec<u8>, ChannelError> {
        self.established = false;
        self.replied = false;
        if let Some(frame) = &self.opening_hello {
            return Ok(frame.clone());
        }
        let frame = self.hello()?;
        self.opening_hello = Some(frame.clone());
        Ok(frame)
    }

    /// Make this side's erasures durable now instead of with the next
    /// cursor update.
    pub fn flush(&mut self) -> Result<(), ChannelError> {
        self.tx.flush()?;
        self.rx.flush()?;
        Ok(())
    }

    /// True once a hello from the peer has been processed on this connection.
    pub fn is_established(&self) -> bool {
        self.established
    }

    /// The answering hello, to be sent once per connection after the first
    /// [`Incoming::Hello`]. Returns `None` when there is nothing to send.
    pub fn hello_reply(&mut self) -> Result<Option<Vec<u8>>, ChannelError> {
        if !self.established || self.replied {
            return Ok(None);
        }
        self.replied = true;
        self.hello().map(Some)
    }

    pub fn tx_inventory(&self) -> Inventory {
        self.tx.inventory()
    }

    pub fn rx_inventory(&self) -> Inventory {
        self.rx.inventory()
    }

    /// Tag verifications that have failed under the current receive key.
    pub fn auth_failures(&self) -> u64 {
        self.auth_failures
    }

    /// True once enough forgeries have been attempted that the peer should
    /// switch to a fresh hash key. The next hello carries the request.
    pub fn needs_key_rotation(&self) -> bool {
        self.auth_failures >= self.cfg.rotate_after_failures
    }

    /// Build a frame carrying `body`. Fails with `Pad(Exhausted)`, consuming
    /// nothing, when the pad cannot cover it.
    pub fn seal(&mut self, msg_type: u8, body: &[u8], encrypt: bool) -> Result<Vec<u8>, ChannelError> {
        if msg_type == MSG_HELLO {
            return Err(ChannelError::ReservedType);
        }
        self.opening_hello = None;
        self.seal_frame(msg_type, body, encrypt)
    }

    /// Build the hello frame. Each side sends one whenever a connection is
    /// established.
    ///
    /// It carries the lowest sequence number this side will still accept and
    /// the lowest key epoch it wants to receive under. The first is how the
    /// two ends agree again after this side has restarted and abandoned part
    /// of a reserved chunk. The second requests a key rotation.
    ///
    /// Both fields only ever move the peer forward to a stated position, so
    /// handling a hello twice, or handling an old one late, changes nothing.
    pub fn hello(&mut self) -> Result<Vec<u8>, ChannelError> {
        let mut body = [0u8; HELLO_LEN];
        body[..8].copy_from_slice(&self.rx.next_seq().to_le_bytes());
        // Ask for a new key only if one exists. If none is left the request
        // could never be met; `needs_key_rotation` stays true and the
        // relationship has to be re-keyed.
        let rotate = self.needs_key_rotation() && self.rx.inventory().keys_left > 0;
        let min_epoch = self.rx.key_epoch() + rotate as u32;
        body[8..].copy_from_slice(&min_epoch.to_le_bytes());
        self.seal_frame(MSG_HELLO, &body, false)
    }

    fn seal_frame(&mut self, msg_type: u8, body: &[u8], encrypt: bool) -> Result<Vec<u8>, ChannelError> {
        if body.len() > self.cfg.max_body {
            return Err(ChannelError::BodyTooLarge);
        }
        let grant = self.tx.take(if encrypt { body.len() as u64 } else { 0 })?;
        let mask = stored_element(&grant.mask)?;
        let key = MacKey::new(stored_element(self.tx.key())?);

        let mut frame = Vec::with_capacity(HEADER_LEN + body.len() + TAG_LEN);
        Header {
            version: VERSION,
            flags: if encrypt { FLAG_ENCRYPTED } else { 0 },
            msg_type,
            reserved: 0,
            sender: self.local,
            receiver: self.peer,
            key_epoch: grant.key_epoch,
            seq: grant.seq,
            enc_offset: if encrypt { grant.enc_offset } else { 0 },
            body_len: body.len() as u32,
        }
        .write(&mut frame);
        frame.extend_from_slice(body);
        if encrypt {
            otp::apply(&mut frame[HEADER_LEN..], &grant.enc_pad).expect("the grant covers the body");
        }
        let tag = mac::tag(&key, mask, &frame).map_err(|_| ChannelError::BodyTooLarge)?;
        frame.extend_from_slice(&tag.to_bytes_vec());
        Ok(frame)
    }

    /// Verify and open a frame. Any error leaves the channel usable, and
    /// only [`ChannelError::BadTag`] counts as a forgery attempt.
    pub fn open(&mut self, frame: &[u8]) -> Result<Incoming, ChannelError> {
        if frame.len() < HEADER_LEN + TAG_LEN {
            return Err(ChannelError::Malformed);
        }
        let (signed, tag_bytes) = frame.split_at(frame.len() - TAG_LEN);
        let header = Header::parse(signed);
        let body = &signed[HEADER_LEN..];

        if header.version != VERSION {
            return Err(ChannelError::UnsupportedVersion);
        }
        if header.sender != self.peer || header.receiver != self.local {
            return Err(ChannelError::WrongChannel);
        }
        let encrypted = header.flags & FLAG_ENCRYPTED != 0;
        if header.flags & !FLAG_ENCRYPTED != 0
            || header.reserved != 0
            || header.body_len as usize != body.len()
            || (!encrypted && header.enc_offset != 0)
        {
            return Err(ChannelError::Malformed);
        }
        if body.len() > self.cfg.max_body {
            return Err(ChannelError::BodyTooLarge);
        }

        // Fetch the key and mask without consuming anything, and verify.
        let (key_bytes, mask_bytes) = self.rx.peek(header.key_epoch, header.seq)?;
        let key = MacKey::new(stored_element(&key_bytes)?);
        let mask = stored_element(&mask_bytes)?;
        let authentic = match Fp127::from_canonical_bytes(tag_bytes) {
            Some(claimed) => mac::verify(&key, mask, signed, claimed),
            None => false,
        };
        if !authentic {
            self.auth_failures = self.auth_failures.saturating_add(1);
            return Err(ChannelError::BadTag);
        }

        // The frame is genuine. Burn its sequence number and decrypt.
        let rotated = header.key_epoch != self.rx.key_epoch();
        let enc = encrypted.then_some((header.enc_offset, body.len() as u64));
        let pad = self.rx.accept(header.key_epoch, header.seq, enc)?;
        // The peer has spoken: the next connection opens with a fresh hello.
        self.opening_hello = None;
        if rotated {
            self.auth_failures = 0;
        }
        let mut body = body.to_vec();
        if let Some(pad) = pad {
            otp::apply(&mut body, &pad).expect("the pad covers the body");
        }

        if header.msg_type != MSG_HELLO {
            return Ok(Incoming::Data { msg_type: header.msg_type, body, encrypted });
        }
        if body.len() != HELLO_LEN {
            return Err(ChannelError::Malformed);
        }
        let peer_next = u64::from_le_bytes(body[..8].try_into().expect("8 bytes"));
        let min_epoch = u32::from_le_bytes(body[8..].try_into().expect("4 bytes"));
        // The receiver is never ahead of the sender's epoch, so it can ask
        // for at most one step.
        if min_epoch > self.tx.key_epoch().saturating_add(1) {
            return Err(ChannelError::Malformed);
        }
        self.tx.skip_to(peer_next)?;
        if min_epoch > self.tx.key_epoch() {
            // Running out of keys must not break the handshake.
            match self.tx.rotate_key() {
                Ok(()) | Err(PadError::Exhausted) => {}
                Err(e) => return Err(e.into()),
            }
        }
        self.established = true;
        Ok(Incoming::Hello)
    }
}
