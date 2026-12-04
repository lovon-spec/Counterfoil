//! Pairwise fingerprints: the stand-in for message digests.
//!
//! A digest lets any two parties check that they hold the same message. No
//! such public function exists without computational assumptions. A keyed
//! universal hash under a secret shared by two parties does the job for
//! those two: a third party, who does not know the key, cannot produce two
//! different messages that the pair will take for the same one, except with
//! probability `L / p` per attempt (see `itl_primitives::mac`).

use crate::PartyId;
use itl_primitives::mac::{self, MacKey};
use itl_primitives::{Field, Fp127};

pub type Fingerprint = [u8; 16];

pub trait Fingerprinter {
    /// The fingerprint of `content` shared with `peer`. Both ends must
    /// compute the same value, and no one else may be able to.
    fn fingerprint(&self, peer: PartyId, content: &[u8]) -> Fingerprint;
}

/// Fingerprints from the polynomial hash over GF(2^127 - 1), one secret key
/// per peer.
pub struct PolyFingerprinter {
    keys: Vec<MacKey<Fp127>>,
}

impl PolyFingerprinter {
    /// `keys[j]` is the key shared with party `j`, a uniform field element.
    pub fn new(keys: Vec<Fp127>) -> Self {
        Self { keys: keys.into_iter().map(MacKey::new).collect() }
    }
}

impl Fingerprinter for PolyFingerprinter {
    fn fingerprint(&self, peer: PartyId, content: &[u8]) -> Fingerprint {
        let h = mac::hash(&self.keys[peer as usize], content).expect("content fits the field");
        let mut out = [0u8; 16];
        h.write_bytes(&mut out);
        out
    }
}
