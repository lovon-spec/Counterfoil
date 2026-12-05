//! Wegman-Carter authentication: a polynomial universal hash with a reusable
//! secret key, masked by a fresh one-time field element per message.
//!
//! # Definition
//!
//! A message of `len` bytes is encoded as the block sequence
//! `b_1 = len`, then the message split into [`Field::CHUNK_BYTES`]-byte
//! little-endian chunks `b_2 ..= b_L` (the last chunk may be short). The
//! encoding is injective: messages of different lengths differ in `b_1`, and
//! messages of equal length differ in some chunk.
//!
//! ```text
//! hash_k(m) = b_1 k^L + b_2 k^(L-1) + ... + b_L k
//! tag       = hash_k(m) + mask
//! ```
//!
//! There is deliberately no `k^0` term. With one, an attacker could change
//! that block and shift the tag by the same amount, forging with certainty.
//!
//! # Security
//!
//! For two distinct messages the difference of their hashes is a nonzero
//! polynomial in `k` of degree at most `L` with zero constant term. So for a
//! uniform key and a uniform mask that is used once, any single forgery
//! attempt succeeds with probability at most `L / p`, against an adversary
//! with unlimited computation. Each failed attempt rules out at most `L` keys,
//! so after `q` failures the bound is `L / (p - qL)`. The channel layer counts
//! failures and rotates the key long before that matters.
//!
//! What callers must guarantee:
//!
//! * a mask is used for exactly one message, ever;
//! * the key and masks are uniform field elements (rejection-sampled);
//! * the message handed in already binds sender, receiver, direction,
//!   sequence number, type and version.
//!
//! MACs are deniable: whoever can verify a tag can also create it.

use crate::field::Field;
use crate::wipe::wipe_value;
use core::fmt;

/// The secret evaluation point of the polynomial hash. Wiped on drop.
pub struct MacKey<F: Field>(F);

impl<F: Field> MacKey<F> {
    pub fn new(k: F) -> Self {
        Self(k)
    }

    pub fn from_canonical_bytes(bytes: &[u8]) -> Option<Self> {
        F::from_canonical_bytes(bytes).map(Self)
    }
}

impl<F: Field> Drop for MacKey<F> {
    fn drop(&mut self) {
        wipe_value(&mut self.0, F::ZERO);
    }
}

impl<F: Field> fmt::Debug for MacKey<F> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("MacKey(redacted)")
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum MacError {
    /// The message length does not fit in one field element.
    MessageTooLong,
}

impl fmt::Display for MacError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("message too long for the authentication field")
    }
}

impl std::error::Error for MacError {}

/// Number of field blocks `L` in the encoding of a `len`-byte message. The
/// forgery bound for a genuine message and a forgery is `L / p` with `L` the
/// block count of the longer of the two, so bound it by the largest message
/// the receiver accepts.
pub fn block_count<F: Field>(len: usize) -> u64 {
    const { assert!(F::CHUNK_BYTES >= 1, "field too small to carry a byte") };
    1 + len.div_ceil(F::CHUNK_BYTES) as u64
}

/// Evaluate the polynomial hash on raw field blocks:
/// `blocks[0] k^L + blocks[1] k^(L-1) + ... + blocks[L-1] k`.
///
/// This is the mathematical core, exposed so its universality can be tested
/// directly. Use [`tag`] and [`verify`] for messages.
pub fn hash_blocks<F: Field>(key: &MacKey<F>, blocks: &[F]) -> F {
    let k = key.0;
    let mut acc = F::ZERO;
    for &b in blocks {
        acc = (acc + b) * k;
    }
    acc
}

/// Hash a byte string. See the module documentation for the encoding.
pub fn hash<F: Field>(key: &MacKey<F>, msg: &[u8]) -> Result<F, MacError> {
    const { assert!(F::CHUNK_BYTES >= 1, "field too small to carry a byte") };
    if msg.len() as u128 >= F::MODULUS {
        return Err(MacError::MessageTooLong);
    }
    let k = key.0;
    let mut acc = F::from_u64(msg.len() as u64) * k;
    for chunk in msg.chunks(F::CHUNK_BYTES) {
        acc = (acc + F::from_chunk(chunk)) * k;
    }
    Ok(acc)
}

/// Compute the tag of `msg` under `key` and the one-time `mask`.
pub fn tag<F: Field>(key: &MacKey<F>, mask: F, msg: &[u8]) -> Result<F, MacError> {
    Ok(hash(key, msg)? + mask)
}

/// Check a tag in constant time. A message too long to have a tag is invalid.
pub fn verify<F: Field>(key: &MacKey<F>, mask: F, msg: &[u8], claimed: F) -> bool {
    match hash(key, msg) {
        Ok(h) => (h + mask).ct_eq(claimed),
        Err(MacError::MessageTooLong) => false,
    }
}
