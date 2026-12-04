//! Randomness: physical sources, health tests, and information-theoretic
//! conditioning.
//!
//! The pipeline is `RawSource -> HealthTested -> ExtractedSource`, and only
//! the end of it implements [`EntropySource`], the interface every consumer of
//! key material uses. There is no deterministic generator anywhere in it and
//! no seed stretching: every output bit is backed by fresh physical entropy.
//!
//! What this cannot remove is the physical assumption. The min-entropy claimed
//! for a raw source comes from an offline assessment of the device, and the
//! extractor's guarantee is only as good as that claim.

mod health;
mod toeplitz;

pub use health::{HealthConfig, HealthFailure, HealthMonitor, HealthTested, DEFAULT_ALPHA_LOG2};
pub use toeplitz::{ExtractedSource, ExtractorError, Toeplitz};

use crate::field::Field;
use core::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum EntropyError {
    /// A continuous health test failed. The source stays failed until an
    /// operator replaces or re-validates it.
    Health(HealthFailure),
    /// The device could not deliver a sample.
    SourceFailure,
}

impl fmt::Display for EntropyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            EntropyError::Health(h) => write!(f, "entropy source failed a health test: {h:?}"),
            EntropyError::SourceFailure => f.write_str("entropy source failed to deliver a sample"),
        }
    }
}

impl std::error::Error for EntropyError {}

/// A physical noise source delivering raw, unconditioned 8-bit samples.
pub trait RawSource {
    fn next_sample(&mut self) -> Result<u8, EntropyError>;
}

/// A source of uniform random bytes fit for key material.
///
/// Implementations must fail closed: on any doubt return an error and leave
/// `out` unusable, never fall back to weaker randomness.
pub trait EntropySource {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError>;
}

impl<T: EntropySource + ?Sized> EntropySource for &mut T {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        (**self).fill(out)
    }
}

/// Draw a uniform field element by rejection sampling, which avoids the bias
/// a modular reduction would introduce.
pub fn sample_field<F: Field, R: EntropySource + ?Sized>(rng: &mut R) -> Result<F, EntropyError> {
    let mut buf = [0u8; 16];
    let buf = &mut buf[..F::BYTES];
    loop {
        rng.fill(buf)?;
        if let Some(x) = F::from_uniform_bytes(buf) {
            crate::wipe::wipe_bytes(buf);
            return Ok(x);
        }
    }
}
