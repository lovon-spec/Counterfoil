//! Wegman-Carter MAC: known answers, and the forgery bound checked exactly by
//! enumerating every key of the 13-bit field GF(8191).

use itl_primitives::mac::{self, MacError, MacKey};
use itl_primitives::{Field, Fp127, Mersenne64};
use itl_testkit::TestRng;

/// The toy field. Small enough to enumerate every key.
type F13 = Mersenne64<13>;
const P13: u64 = 8191;

#[test]
fn fp127_known_answers() {
    // Computed with an independent Python implementation of the definition.
    let key = MacKey::new(Fp127::new(0x0123_4567_89ab_cdef_0fed_cba9_8765_4321));
    let mask = Fp127::new(0x7edc_ba98_7654_3210_0123_4567_89ab_cdef);
    let all_bytes: Vec<u8> = (0..=255u8).collect();
    let cases: [(&[u8], u128, u128); 4] = [
        (b"", 0, 0x7edc_ba98_7654_3210_0123_4567_89ab_cdef),
        (b"a", 0x33a4_78db_76f6_02e7_8f8d_5a3a_7245_f9d5, 0x3281_3373_ed4a_34f7_90b0_9fa1_fbf1_c7c5),
        (
            b"information-theoretic ledger",
            0x6d59_bf16_9bf1_93ef_9168_686e_9360_d55b,
            0x6c36_79af_1245_c5ff_928b_add6_1d0c_a34b,
        ),
        (&all_bytes, 0x5184_e86c_7fae_d019_d9dc_6e5a_c7d6_7897, 0x5061_a304_f603_0229_daff_b3c2_5182_4687),
    ];
    for (msg, hash, tag) in cases {
        assert_eq!(mac::hash(&key, msg).unwrap().value(), hash);
        let t = mac::tag(&key, mask, msg).unwrap();
        assert_eq!(t.value(), tag);
        assert!(mac::verify(&key, mask, msg, t));
    }
}

#[test]
fn byte_hash_is_the_block_polynomial_of_the_documented_encoding() {
    let mut rng = TestRng::new(3);
    for len in [0usize, 1, 14, 15, 16, 29, 30, 31, 100] {
        let msg = rng.bytes(len);
        let key = MacKey::new(Fp127::new(rng.next_u64() as u128 * 0x1_0000_0001_0000_0001));
        let mut blocks = vec![Fp127::from_u64(len as u64)];
        blocks.extend(msg.chunks(15).map(Fp127::from_chunk));
        assert_eq!(blocks.len() as u64, mac::block_count::<Fp127>(len));
        assert_eq!(mac::hash(&key, &msg).unwrap(), mac::hash_blocks(&key, &blocks));
    }
}

#[test]
fn verification_rejects_any_change() {
    let mut rng = TestRng::new(4);
    let key = MacKey::new(Fp127::new(0x1111_2222_3333_4444_5555_6666_7777_8888));
    let other_key = MacKey::new(Fp127::new(0x1111_2222_3333_4444_5555_6666_7777_8889));
    let mask = Fp127::new(0x0999_aaaa_bbbb_cccc_dddd_eeee_ffff_0000);
    let msg = rng.bytes(200);
    let tag = mac::tag(&key, mask, &msg).unwrap();
    assert!(mac::verify(&key, mask, &msg, tag));

    for bit in 0..msg.len() * 8 {
        let mut m = msg.clone();
        m[bit / 8] ^= 1 << (bit % 8);
        assert!(!mac::verify(&key, mask, &m, tag), "flipped message bit {bit}");
    }
    for bit in 0..127 {
        assert!(!mac::verify(&key, mask, &msg, Fp127::new(tag.value() ^ (1 << bit))));
        assert!(!mac::verify(&key, Fp127::new(mask.value() ^ (1 << bit)), &msg, tag));
    }
    assert!(!mac::verify(&other_key, mask, &msg, tag));

    // Length changes, including appended and removed zero bytes.
    let mut longer = msg.clone();
    longer.push(0);
    assert!(!mac::verify(&key, mask, &longer, tag));
    assert!(!mac::verify(&key, mask, &msg[..msg.len() - 1], tag));
    assert_ne!(mac::hash(&key, &[]).unwrap(), mac::hash(&key, &[0]).unwrap());
    assert_ne!(mac::hash(&key, &[0]).unwrap(), mac::hash(&key, &[0, 0]).unwrap());
}

#[test]
fn message_length_must_fit_in_the_field() {
    let key = MacKey::new(F13::new(77));
    assert!(mac::hash(&key, &vec![1u8; (P13 - 1) as usize]).is_ok());
    assert_eq!(mac::hash(&key, &vec![1u8; P13 as usize]), Err(MacError::MessageTooLong));
    assert!(!mac::verify(&key, F13::ZERO, &vec![1u8; P13 as usize], F13::ZERO));
}

/// For one pair of distinct messages, the best forgery an unbounded adversary
/// can make after seeing `(m, tag)` is `(m', tag + delta)` for the most likely
/// value `delta` of `hash_k(m') - hash_k(m)`. Count, over every key, how often
/// the most likely difference occurs.
fn best_forgery_key_count(m: &[u8], m2: &[u8]) -> u64 {
    let mut histogram = vec![0u32; P13 as usize];
    for k in 0..P13 {
        let key = MacKey::new(F13::new(k));
        let delta = mac::hash(&key, m2).unwrap() - mac::hash(&key, m).unwrap();
        histogram[delta.value() as usize] += 1;
    }
    *histogram.iter().max().unwrap() as u64
}

#[test]
fn forgery_probability_never_exceeds_blocks_over_p() {
    let mut rng = TestRng::new(5);
    let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = vec![
        (vec![], vec![0]),
        (vec![0], vec![0, 0]),
        (vec![1, 2, 3], vec![1, 2, 3, 0]),
        (vec![1, 2, 3], vec![1, 2, 4]),
        (vec![0; 40], vec![0; 41]),
        (vec![255; 40], vec![254; 40]),
    ];
    for _ in 0..150 {
        let a = {
            let len = rng.below(40) as usize;
            rng.bytes(len)
        };
        let b = match rng.below(3) {
            // Unrelated message.
            0 => {
                let len = rng.below(40) as usize;
                rng.bytes(len)
            }
            // Same length, one byte changed.
            1 if !a.is_empty() => {
                let mut b = a.clone();
                let i = rng.below(a.len() as u64) as usize;
                b[i] ^= 1 + rng.below(255) as u8;
                b
            }
            // Extension by a few bytes.
            _ => {
                let mut b = a.clone();
                let extra = 1 + rng.below(4) as usize;
                b.extend(rng.bytes(extra));
                b
            }
        };
        if a != b {
            pairs.push((a, b));
        }
    }
    let mut worst_ratio = 0f64;
    for (a, b) in &pairs {
        let blocks = mac::block_count::<F13>(a.len().max(b.len()));
        let count = best_forgery_key_count(a, b);
        assert!(count <= blocks, "{count} keys forge but the bound is {blocks} for {a:?} / {b:?}");
        worst_ratio = worst_ratio.max(count as f64 / blocks as f64);
    }
    // The bound is not vacuous: some pair comes within a factor of 4 of it.
    assert!(worst_ratio > 0.25, "closest approach to the bound was {worst_ratio}");
}

/// Build a forgery that meets the bound exactly. Pick `l` distinct roots and
/// let `G(x) = prod (x - r)`. Shifting the message blocks by the non-constant
/// coefficients of `G` shifts the hash by `G(k) - G(0)`, so the forged tag
/// `tag - G(0)` verifies exactly when `k` is one of the roots.
fn tight_forgery(rng: &mut TestRng, blocks: &[F13]) -> (Vec<F13>, F13) {
    let l = blocks.len();
    let mut roots = std::collections::BTreeSet::new();
    while roots.len() < l {
        roots.insert(rng.below(P13));
    }
    // Coefficients of G, constant term first.
    let mut g = vec![F13::ZERO; l + 1];
    g[0] = F13::ONE;
    for (i, &r) in roots.iter().enumerate() {
        let r = F13::new(r);
        for j in (0..=i).rev() {
            let c = g[j];
            g[j + 1] += c;
            g[j] = -(c * r);
        }
    }
    // The coefficient of k^j belongs to block index l - j.
    let forged: Vec<F13> = (0..l).map(|i| blocks[i] + g[l - i]).collect();
    (forged, -g[0])
}

#[test]
fn a_crafted_forgery_succeeds_for_exactly_l_keys() {
    let mut rng = TestRng::new(6);
    for l in [1usize, 2, 5, 16, 64] {
        let blocks: Vec<F13> = (0..l).map(|_| F13::new(rng.below(P13))).collect();
        let (forged, delta) = tight_forgery(&mut rng, &blocks);
        assert_ne!(forged, blocks);
        let winning_keys = (0..P13)
            .filter(|&k| {
                let key = MacKey::new(F13::new(k));
                mac::hash_blocks(&key, &forged) - mac::hash_blocks(&key, &blocks) == delta
            })
            .count();
        assert_eq!(winning_keys, l, "forgery probability must be exactly l/p for l = {l}");
    }
}

#[test]
fn empirical_forgery_rate_matches_l_over_p() {
    // The adversary sees one tagged message and submits the crafted forgery.
    // Keys and masks are fresh for every trial.
    let mut rng = TestRng::new(7);
    let l = 16usize;
    let trials = 400_000u64;
    let mut successes = 0u64;
    for _ in 0..trials {
        let key = MacKey::new(F13::new(rng.below(P13)));
        let mask = F13::new(rng.below(P13));
        let blocks: Vec<F13> = (0..l).map(|_| F13::new(rng.below(P13))).collect();
        let tag = mac::hash_blocks(&key, &blocks) + mask;
        let (forged, delta) = tight_forgery(&mut rng, &blocks);
        if (mac::hash_blocks(&key, &forged) + mask).ct_eq(tag + delta) {
            successes += 1;
        }
    }
    let p = l as f64 / P13 as f64;
    let expected = trials as f64 * p;
    let sigma = (trials as f64 * p * (1.0 - p)).sqrt();
    assert!(
        (successes as f64 - expected).abs() < 5.0 * sigma,
        "{successes} forgeries in {trials} trials; expected {expected:.0} +/- {sigma:.0}"
    );
}

#[test]
fn blind_guessing_succeeds_at_rate_one_over_p() {
    // Without seeing any tag for this mask, a guess is right with
    // probability 1/p whatever the message and whatever the guess. The
    // guesses are fixed values, so a verifier that ignored the key or the
    // mask would accept at a very different rate.
    let mut rng = TestRng::new(8);
    let trials = 2_000_000u64;
    let mut successes = 0u64;
    for i in 0..trials {
        let key = MacKey::new(F13::new(rng.below(P13)));
        let mask = F13::new(rng.below(P13));
        let msg = rng.next_u64().to_le_bytes();
        let guess = F13::new([0, 1, 4242][(i % 3) as usize]);
        if mac::verify(&key, mask, &msg, guess) {
            successes += 1;
        }
    }
    let p = 1.0 / P13 as f64;
    let expected = trials as f64 * p;
    let sigma = (trials as f64 * p * (1.0 - p)).sqrt();
    assert!((successes as f64 - expected).abs() < 5.0 * sigma, "{successes} vs {expected:.0}");
}
