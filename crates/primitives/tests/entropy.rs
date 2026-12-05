//! Entropy pipeline: the extractor against a naive matrix product, health
//! tests failing closed, and unbiased field sampling.

use itl_primitives::entropy::{
    sample_field, EntropyError, EntropySource, ExtractedSource, ExtractorError, HealthFailure, HealthTested,
    RawSource, Toeplitz,
};
use itl_primitives::Mersenne64;
use itl_testkit::TestRng;

fn bit(bytes: &[u8], i: usize) -> u8 {
    (bytes[i / 8] >> (i % 8)) & 1
}

/// `y = T x` with `T[i][j] = seed[i - j + n - 1]`, one bit at a time.
fn toeplitz_naive(seed: &[u8], n: usize, m: usize, input: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; m / 8];
    for i in 0..m {
        let mut acc = 0u8;
        for j in 0..n {
            acc ^= bit(seed, i + n - 1 - j) & bit(input, j);
        }
        out[i / 8] |= acc << (i % 8);
    }
    out
}

#[test]
fn toeplitz_matches_the_naive_matrix_product() {
    let mut rng = TestRng::new(30);
    for (n, m) in [(8usize, 8usize), (64, 32), (72, 64), (256, 128), (1024, 384), (128, 200)] {
        let seed = rng.bytes(Toeplitz::seed_bits_required(n, m).div_ceil(8));
        let ext = Toeplitz::new(&seed, n, m).unwrap();
        for _ in 0..8 {
            let input = rng.bytes(n / 8);
            let mut out = vec![0u8; m / 8];
            ext.extract(&input, &mut out);
            assert_eq!(out, toeplitz_naive(&seed, n, m, &input), "n = {n}, m = {m}");
        }
    }
}

#[test]
fn toeplitz_is_linear() {
    let mut rng = TestRng::new(31);
    let (n, m) = (512usize, 256usize);
    let ext = Toeplitz::new(&rng.bytes(96), n, m).unwrap();
    let (a, b) = (rng.bytes(n / 8), rng.bytes(n / 8));
    let xor: Vec<u8> = a.iter().zip(&b).map(|(x, y)| x ^ y).collect();
    let run = |input: &[u8]| {
        let mut out = vec![0u8; m / 8];
        ext.extract(input, &mut out);
        out
    };
    let expected: Vec<u8> = run(&a).iter().zip(run(&b)).map(|(x, y)| x ^ y).collect();
    assert_eq!(run(&xor), expected);
    assert_eq!(run(&vec![0u8; n / 8]), vec![0u8; m / 8]);
}

#[test]
fn toeplitz_rejects_bad_parameters() {
    assert!(matches!(Toeplitz::new(&[0; 16], 64, 65), Err(ExtractorError::BadDimensions)));
    assert!(matches!(Toeplitz::new(&[0; 16], 0, 64), Err(ExtractorError::BadDimensions)));
    // 64 + 64 - 1 = 127 bits are needed; 15 bytes carry only 120.
    assert!(matches!(Toeplitz::new(&[0; 15], 64, 64), Err(ExtractorError::SeedTooShort)));
    assert!(Toeplitz::new(&[7; 16], 64, 64).is_ok());
    // An erased seed would map every input to zero.
    assert!(matches!(Toeplitz::new(&[0; 16], 64, 64), Err(ExtractorError::ZeroSeed)));
}

#[test]
fn extractor_output_length_is_capped_by_the_entropy_claim() {
    // 128 samples at 4 bits each carry 512 bits of min-entropy. With 64 bits
    // of security, at most 512 - 128 = 384 bits may be extracted per block.
    let mut rng = TestRng::new(32);
    let seed = rng.bytes(200);
    let build = |m: usize| {
        let raw = HealthTested::new(TestRng::new(33), 4000).unwrap();
        ExtractedSource::new(raw, Toeplitz::new(&seed, 1024, m).unwrap(), 64)
    };
    assert!(build(384).is_ok());
    assert!(matches!(build(392), Err(ExtractorError::InsufficientEntropy)));

    let mut source = build(384).unwrap();
    let mut a = vec![0u8; 1000];
    let mut b = vec![0u8; 1000];
    source.fill(&mut a).unwrap();
    source.fill(&mut b).unwrap();
    assert_ne!(a, b);
    // Roughly half the bits are set.
    let ones: u32 = a.iter().chain(&b).map(|x| x.count_ones()).sum();
    assert!((7600..8400).contains(&ones), "{ones} of 16000 bits set");
}

/// A device that works for a while, sticks at one value for a while, and
/// then works again.
struct Sticking {
    rng: TestRng,
    healthy_samples: u32,
    stuck_samples: u32,
}

impl RawSource for Sticking {
    fn next_sample(&mut self) -> Result<u8, EntropyError> {
        if self.healthy_samples > 0 {
            self.healthy_samples -= 1;
        } else if self.stuck_samples > 0 {
            self.stuck_samples -= 1;
            return Ok(0xAA);
        }
        self.rng.next_sample()
    }
}

#[test]
fn a_stuck_source_fails_closed_and_stays_failed() {
    let raw = HealthTested::new(Sticking { rng: TestRng::new(34), healthy_samples: 5000, stuck_samples: 50 }, 4000).unwrap();
    let mut rng = TestRng::new(35);
    let ext = Toeplitz::new(&rng.bytes(200), 1024, 384).unwrap();
    let mut source = ExtractedSource::new(raw, ext, 64).unwrap();

    let mut out = vec![0x55u8; 4096];
    let err = source.fill(&mut out).unwrap_err();
    assert_eq!(err, EntropyError::Health(HealthFailure::RepetitionCount));
    assert!(out.iter().all(|&b| b == 0), "a failed fill must not leave partial output behind");
    // The device has recovered by now. The failure must stay latched.
    let mut small = [0u8; 8];
    assert_eq!(source.fill(&mut small), Err(EntropyError::Health(HealthFailure::RepetitionCount)));
}

/// A device far more biased than its assessment: a third of its samples
/// are zero, at random positions. It never emits zero twice in a row, so
/// the repetition test cannot see it.
struct Biased(TestRng, bool);

impl RawSource for Biased {
    fn next_sample(&mut self) -> Result<u8, EntropyError> {
        self.1 = !self.1 && self.0.chance(1, 2);
        Ok(if self.1 { 0 } else { 1 + self.0.below(255) as u8 })
    }
}

#[test]
fn a_biased_source_is_caught_by_the_proportion_test() {
    // Claimed 4 bits per sample; the true min-entropy is about 1.6 bits.
    let mut failure = None;
    match HealthTested::new(Biased(TestRng::new(36), false), 4000) {
        Err(e) => failure = Some(e),
        Ok(mut raw) => {
            for _ in 0..100_000 {
                if let Err(e) = raw.next_sample() {
                    failure = Some(e);
                    break;
                }
            }
        }
    }
    assert_eq!(failure, Some(EntropyError::Health(HealthFailure::AdaptiveProportion)));
}

/// A device that degrades into alternating between two values. It never
/// repeats, so only the proportion test can catch it, a window later.
struct Degrading {
    rng: TestRng,
    healthy_samples: u64,
    flip: bool,
}

impl RawSource for Degrading {
    fn next_sample(&mut self) -> Result<u8, EntropyError> {
        if self.healthy_samples > 0 {
            self.healthy_samples -= 1;
            return self.rng.next_sample();
        }
        self.flip = !self.flip;
        Ok(if self.flip { 0x3C } else { 0xC3 })
    }
}

#[test]
fn nothing_extracted_from_degraded_samples_is_ever_released() {
    // 128 samples go into each 48-byte block. Whatever the moment the device
    // degrades, only blocks made entirely of healthy samples may come out.
    let mut rng = TestRng::new(39);
    for healthy_after_startup in [0u64, 128, 300, 512, 700, 1000, 2048] {
        let device = Degrading { rng: rng.fork(), healthy_samples: 1024 + healthy_after_startup, flip: false };
        let raw = HealthTested::new(device, 4000).unwrap();
        let ext = Toeplitz::new(&rng.bytes(200), 1024, 384).unwrap();
        let mut source = ExtractedSource::new(raw, ext, 64).unwrap();
        let mut released = 0u64;
        let failure = loop {
            let mut block = [0u8; 48];
            match source.fill(&mut block) {
                Ok(()) => released += 1,
                Err(e) => break e,
            }
            assert!(released < 1000, "the degraded device was never caught");
        };
        assert_eq!(failure, EntropyError::Health(HealthFailure::AdaptiveProportion));
        assert!(
            released * 128 <= healthy_after_startup,
            "{released} blocks released from {healthy_after_startup} healthy samples"
        );
    }
}

#[test]
fn a_healthy_source_does_not_trip_the_tests() {
    let mut raw = HealthTested::new(TestRng::new(37), 7500).unwrap();
    for _ in 0..2_000_000 {
        raw.next_sample().unwrap();
    }
}

#[test]
fn field_sampling_is_unbiased() {
    // GF(31) elements come from 5-bit draws with the value 31 redrawn. Every
    // element must be equally likely. A modular reduction would instead make
    // zero twice as likely as the rest.
    type F31 = Mersenne64<5>;
    let mut rng = TestRng::new(38);
    let per_value = 20_000u64;
    let mut counts = [0u64; 31];
    for _ in 0..31 * per_value {
        counts[sample_field::<F31, _>(&mut rng).unwrap().value() as usize] += 1;
    }
    let sigma = (per_value as f64 * (30.0 / 31.0)).sqrt();
    for (v, &c) in counts.iter().enumerate() {
        assert!((c as f64 - per_value as f64).abs() < 5.0 * sigma, "value {v} drawn {c} times");
    }
}
