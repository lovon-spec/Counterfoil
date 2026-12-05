//! Toeplitz-matrix randomness extraction.
//!
//! A binary Toeplitz matrix `T` with `m` rows and `n` columns is constant
//! along its diagonals, so it is described by `n + m - 1` seed bits:
//! `T[i][j] = seed[i - j + n - 1]`. The family of all such matrices is
//! 2-universal, so by the Leftover Hash Lemma `y = T x` is within statistical
//! distance `eps` of uniform, even given the seed, whenever the input has
//! min-entropy `k` and `m <= k - 2 log2(1/eps)`.
//!
//! The seed must be uniform and independent of the source. It may be public
//! and may be reused across blocks, in which case the distances add up: after
//! `N` blocks the output is within `N * eps` of uniform.
//!
//! Bit `i` of a byte string is bit `i % 8` of byte `i / 8`.

use super::{EntropyError, EntropySource, HealthTested, RawSource};
use crate::wipe::{wipe_bytes, wipe_slice};
use core::fmt;
use std::collections::VecDeque;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractorError {
    /// Input and output sizes must be positive multiples of 8 bits.
    BadDimensions,
    /// The seed has fewer than `input_bits + output_bits - 1` bits.
    SeedTooShort,
    /// The seed is all zeros: an erased or never-provisioned seed. It would
    /// map every input to zero.
    ZeroSeed,
    /// The block does not carry enough min-entropy for the requested output
    /// length and security level.
    InsufficientEntropy,
}

impl fmt::Display for ExtractorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ExtractorError {}

/// A fixed Toeplitz matrix.
pub struct Toeplitz {
    seed: Vec<u64>,
    input_bits: usize,
    output_bits: usize,
}

impl Toeplitz {
    pub const fn seed_bits_required(input_bits: usize, output_bits: usize) -> usize {
        input_bits + output_bits - 1
    }

    pub fn new(seed: &[u8], input_bits: usize, output_bits: usize) -> Result<Self, ExtractorError> {
        if input_bits == 0 || output_bits == 0 || !input_bits.is_multiple_of(8) || !output_bits.is_multiple_of(8) {
            return Err(ExtractorError::BadDimensions);
        }
        let need = Self::seed_bits_required(input_bits, output_bits);
        if seed.len() * 8 < need {
            return Err(ExtractorError::SeedTooShort);
        }
        if seed[..need.div_ceil(8)].iter().all(|&b| b == 0) {
            return Err(ExtractorError::ZeroSeed);
        }
        // Pack the seed into words, with zero padding so that reading a full
        // 64-bit window at the last used offset stays in bounds. The padding
        // only ever reaches output bits past `output_bits`, which are dropped.
        let mut words = vec![0u64; need / 64 + 3];
        for (i, &byte) in seed[..need.div_ceil(8)].iter().enumerate() {
            words[i / 8] |= (byte as u64) << (8 * (i % 8));
        }
        Ok(Self { seed: words, input_bits, output_bits })
    }

    pub fn input_bytes(&self) -> usize {
        self.input_bits / 8
    }

    pub fn output_bytes(&self) -> usize {
        self.output_bits / 8
    }

    /// The 64 seed bits starting at `bit`.
    #[inline]
    fn window(&self, bit: usize) -> u64 {
        let (word, shift) = (bit / 64, bit % 64);
        let lo = self.seed[word] >> shift;
        let hi = if shift == 0 { 0 } else { self.seed[word + 1] << (64 - shift) };
        lo | hi
    }

    /// Compute `out = T * input` over GF(2). Branch-free in the input.
    pub fn extract(&self, input: &[u8], out: &mut [u8]) {
        assert_eq!(input.len(), self.input_bytes());
        assert_eq!(out.len(), self.output_bytes());
        let mut acc = vec![0u64; self.output_bits.div_ceil(64)];
        for j in 0..self.input_bits {
            let bit = (input[j / 8] >> (j % 8)) & 1;
            let mask = (bit as u64).wrapping_neg();
            // Column j of T is the seed read from offset n - 1 - j.
            let start = self.input_bits - 1 - j;
            for (q, word) in acc.iter_mut().enumerate() {
                *word ^= mask & self.window(start + 64 * q);
            }
        }
        for (i, byte) in out.iter_mut().enumerate() {
            *byte = (acc[i / 8] >> (8 * (i % 8))) as u8;
        }
        wipe_slice(&mut acc, 0);
    }
}

/// Uniform bytes extracted from a health-tested physical source.
///
/// An extracted block is held back until the proportion-test window after
/// the one containing its last sample has closed. Without the delay, a
/// source that degrades would keep producing output for up to a window
/// before the test could notice. With it, a detected failure discards every
/// block the degraded samples went into.
pub struct ExtractedSource<S: RawSource> {
    raw: HealthTested<S>,
    extractor: Toeplitz,
    input: Vec<u8>,
    /// Extracted blocks not yet released, with the sample count at which
    /// each may be.
    held: VecDeque<(u64, Vec<u8>)>,
    output: Vec<u8>,
    available: usize,
}

impl<S: RawSource> ExtractedSource<S> {
    /// Combine a source and an extractor.
    ///
    /// Each input block of `n / 8` samples is credited with the source's
    /// assessed min-entropy `k`. Construction fails unless
    /// `output_bits + 2 * security_bits <= k`, which makes every output block
    /// within `2^-security_bits` of uniform.
    pub fn new(
        raw: HealthTested<S>,
        extractor: Toeplitz,
        security_bits: u32,
    ) -> Result<Self, ExtractorError> {
        let samples = extractor.input_bytes() as u64;
        let k_bits = samples * raw.min_entropy_millibits() as u64 / 1000;
        if extractor.output_bits as u64 + 2 * security_bits as u64 > k_bits {
            return Err(ExtractorError::InsufficientEntropy);
        }
        let input = vec![0u8; extractor.input_bytes()];
        let output = vec![0u8; extractor.output_bytes()];
        Ok(Self { raw, extractor, input, held: VecDeque::new(), output, available: 0 })
    }

    fn extract_block(&mut self) -> Result<(), EntropyError> {
        for slot in self.input.iter_mut() {
            *slot = self.raw.next_sample()?;
        }
        let mut block = vec![0u8; self.extractor.output_bytes()];
        self.extractor.extract(&self.input, &mut block);
        wipe_bytes(&mut self.input);
        let window = self.raw.apt_window() as u64;
        let release_at = ((self.raw.samples_tested() - 1) / window + 2) * window;
        self.held.push_back((release_at, block));
        Ok(())
    }

    fn refill(&mut self) -> Result<(), EntropyError> {
        loop {
            match self.held.front() {
                Some((release_at, _)) if *release_at <= self.raw.samples_tested() => break,
                _ => self.extract_block()?,
            }
        }
        let (_, mut block) = self.held.pop_front().expect("a block is ready");
        self.output.copy_from_slice(&block);
        wipe_bytes(&mut block);
        self.available = self.output.len();
        Ok(())
    }

    fn discard_held(&mut self) {
        for (_, block) in self.held.iter_mut() {
            wipe_bytes(block);
        }
        self.held.clear();
    }
}

impl<S: RawSource> EntropySource for ExtractedSource<S> {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        let mut written = 0;
        while written < out.len() {
            if self.available == 0 {
                if let Err(e) = self.refill() {
                    // Fail closed: hand back nothing usable, and drop every
                    // block the suspect samples may have gone into.
                    wipe_bytes(out);
                    self.discard_held();
                    return Err(e);
                }
            }
            let start = self.output.len() - self.available;
            let take = self.available.min(out.len() - written);
            out[written..written + take].copy_from_slice(&self.output[start..start + take]);
            // Each extracted byte is handed out once and then erased.
            wipe_bytes(&mut self.output[start..start + take]);
            self.available -= take;
            written += take;
        }
        Ok(())
    }
}

impl<S: RawSource> Drop for ExtractedSource<S> {
    fn drop(&mut self) {
        self.discard_held();
        wipe_bytes(&mut self.input);
        wipe_bytes(&mut self.output);
    }
}
