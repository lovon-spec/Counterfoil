//! Pad storage and the authenticated, optionally encrypted channel built on
//! it.
//!
//! Each pairwise relationship has two directions, and each direction has its
//! own key material in three regions:
//!
//! * `keys`: Wegman-Carter hash keys, one per key epoch;
//! * `masks`: one one-time mask per frame, indexed by sequence number;
//! * `enc`: one-time-pad bytes, consumed front to back.
//!
//! The sender of a direction holds these as a [`pad::TxPad`], the receiver as
//! a [`pad::RxPad`]. A [`channel::Channel`] pairs one of each.
//!
//! # The rule everything here serves
//!
//! **Pad material is used at most once, whatever crashes.** A durable cursor
//! is advanced and synced *before* the bytes it covers are used, in chunks so
//! that the sync is amortized. After a crash the unused remainder of a chunk
//! is skipped and burned. Consumed bytes are overwritten on disk. When a
//! region runs out, sending stops.
//!
//! Overwriting only erases on media that write in place. Flash translation
//! layers and copy-on-write file systems keep old blocks, and the usual
//! remedy, encrypting and destroying the key, is computational. Production
//! pads belong on raw conventional hard drives.

#![forbid(unsafe_code)]

pub mod channel;
pub mod pad;
pub mod provision;
pub mod record;
pub mod store;
pub mod transport;

use std::fmt;
use std::io;

#[derive(Debug)]
pub enum PadError {
    Io(io::Error),
    /// Key material for this direction is used up. Nothing is ever reused.
    Exhausted,
    /// Stored state failed validation. The relationship must be re-keyed.
    Corrupt(&'static str),
    /// The sequence number was already accepted or abandoned.
    Replay,
    /// The sequence number or pad range lies beyond the provisioned material.
    OutOfRange,
    /// The key epoch is neither the current one nor the next.
    BadEpoch,
    /// The frame names pad bytes that were already consumed.
    BadEncRange,
}

impl fmt::Display for PadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for PadError {}

impl From<io::Error> for PadError {
    fn from(e: io::Error) -> Self {
        PadError::Io(e)
    }
}
