//! Shamir sharing: reconstruction, exact privacy on a small field, and
//! error correction at and beyond the decoding radius.

use itl_primitives::entropy::{EntropyError, EntropySource};
use itl_primitives::shamir::{reconstruct, reconstruct_robust, share, ShamirError, Share};
use itl_primitives::{Field, Fp61, Mersenne64};
use itl_testkit::TestRng;

fn random_fp61(rng: &mut TestRng) -> Fp61 {
    Fp61::new(rng.below(Fp61::P))
}

/// Corrupt `count` distinct shares with random wrong values. Returns the
/// evaluation points that were corrupted, sorted.
fn corrupt(rng: &mut TestRng, shares: &mut [Share<Fp61>], count: usize) -> Vec<u32> {
    let mut picked = std::collections::BTreeSet::new();
    while picked.len() < count {
        picked.insert(rng.below(shares.len() as u64) as usize);
    }
    for &i in &picked {
        let old = shares[i].y;
        while shares[i].y == old {
            shares[i].y = random_fp61(rng);
        }
    }
    let mut points: Vec<u32> = picked.iter().map(|&i| shares[i].x).collect();
    points.sort();
    points
}

#[test]
fn any_threshold_subset_reconstructs() {
    let mut rng = TestRng::new(20);
    for (degree, n) in [(0usize, 1usize), (1, 4), (1, 5), (2, 7), (2, 9), (10, 31)] {
        for _ in 0..20 {
            let secret = random_fp61(&mut rng);
            let shares = share(secret, degree, n, &mut rng).unwrap();
            assert_eq!(shares.len(), n);
            assert_eq!(reconstruct(&shares, degree), Ok(secret));
            // A random subset of exactly degree + 1 shares, in random order.
            let mut subset = shares.clone();
            for i in (1..subset.len()).rev() {
                subset.swap(i, rng.below(i as u64 + 1) as usize);
            }
            subset.truncate(degree + 1);
            assert_eq!(reconstruct(&subset, degree), Ok(secret));
            assert_eq!(reconstruct_robust(&subset, degree).unwrap().secret, secret);
        }
    }
}

#[test]
fn plain_reconstruction_detects_a_wrong_share() {
    let mut rng = TestRng::new(21);
    let secret = random_fp61(&mut rng);
    let mut shares = share(secret, 2, 7, &mut rng).unwrap();
    corrupt(&mut rng, &mut shares, 1);
    assert_eq!(reconstruct(&shares, 2), Err(ShamirError::Inconsistent));
}

#[test]
fn robust_reconstruction_corrects_up_to_the_radius_and_names_the_culprits() {
    let mut rng = TestRng::new(22);
    // (degree, shares dealt, shares that arrive). The first three are the
    // n = 3f + 1 setting with everything present; the last three are the
    // n = 4f + 1 setting with f shares missing.
    for (degree, n, present) in [(1, 4, 4), (2, 7, 7), (10, 31, 31), (1, 5, 4), (2, 9, 7), (5, 21, 16)] {
        let radius = (present - degree - 1) / 2;
        assert_eq!(radius, degree, "these settings tolerate exactly `degree` bad shares");
        for errors in 0..=radius {
            for _ in 0..10 {
                let secret = random_fp61(&mut rng);
                let all = share(secret, degree, n, &mut rng).unwrap();
                let mut received = all.clone();
                for i in (1..received.len()).rev() {
                    received.swap(i, rng.below(i as u64 + 1) as usize);
                }
                received.truncate(present);
                let bad = corrupt(&mut rng, &mut received, errors);

                let decoded = reconstruct_robust(&received, degree).unwrap();
                assert_eq!(decoded.secret, secret);
                let mut named = decoded.bad_shares.clone();
                named.sort();
                assert_eq!(named, bad);
                // The decoded polynomial reproduces every share that was dealt.
                assert_eq!(decoded.polynomial.len(), degree + 1);
                for s in &all {
                    let x = Fp61::from_u64(s.x as u64);
                    let y = decoded.polynomial.iter().rev().fold(Fp61::ZERO, |acc, &c| acc * x + c);
                    assert_eq!(y, s.y);
                }
            }
        }
    }
}

#[test]
fn random_errors_beyond_the_radius_are_reported() {
    let mut rng = TestRng::new(23);
    for (degree, n) in [(1usize, 4usize), (2, 7), (10, 31)] {
        for _ in 0..20 {
            let mut shares = share(random_fp61(&mut rng), degree, n, &mut rng).unwrap();
            corrupt(&mut rng, &mut shares, degree + 1);
            assert_eq!(reconstruct_robust(&shares, degree), Err(ShamirError::TooManyErrors));
        }
    }
}

#[test]
fn coordinated_errors_beyond_the_radius_can_substitute_the_secret() {
    // Negative control for the threshold assumption. With degree + 1 colluding
    // holders out of 3 * degree + 1, the colluders can place their shares on a
    // second polynomial that also passes through `degree` honest shares. That
    // polynomial then agrees with a majority-sized set and the decoder returns
    // it. No decoder can do better: the bound on corruptions is load-bearing.
    let mut rng = TestRng::new(24);
    let (degree, n) = (2usize, 7usize);
    let secret = Fp61::new(1111);
    let fake = Fp61::new(2222);
    let honest = share(secret, degree, n, &mut rng).unwrap();

    // A polynomial with constant term `fake` through the first `degree`
    // honest shares.
    let mut anchor = vec![Share { x: 0, y: fake }];
    anchor.extend_from_slice(&honest[..degree]);
    let eval_fake = |x: u32| -> Fp61 {
        // Lagrange evaluation through the anchor points.
        let xf = Fp61::from_u64(x as u64);
        let mut total = Fp61::ZERO;
        for (i, a) in anchor.iter().enumerate() {
            let mut term = a.y;
            for (j, b) in anchor.iter().enumerate() {
                if i != j {
                    let (xi, xj) = (Fp61::from_u64(a.x as u64), Fp61::from_u64(b.x as u64));
                    term *= (xf - xj) * (xi - xj).inv();
                }
            }
            total += term;
        }
        total
    };
    let mut tampered = honest.clone();
    for s in tampered[degree..2 * degree + 1].iter_mut() {
        s.y = eval_fake(s.x);
    }
    let decoded = reconstruct_robust(&tampered, degree).unwrap();
    assert_eq!(decoded.secret, fake);
}

/// An entropy source that replays a script, to enumerate every polynomial.
struct Script(Vec<u8>, usize);

impl EntropySource for Script {
    fn fill(&mut self, out: &mut [u8]) -> Result<(), EntropyError> {
        for b in out {
            *b = *self.0.get(self.1).ok_or(EntropyError::SourceFailure)?;
            self.1 += 1;
        }
        Ok(())
    }
}

#[test]
fn any_d_shares_are_exactly_independent_of_the_secret() {
    // Over GF(31) with degree 2, enumerate all 31^2 choices of the random
    // coefficients. For every secret, every pair of shares must take each of
    // the 31^2 possible values exactly once. Three shares, by contrast, must
    // determine the secret.
    type F31 = Mersenne64<5>;
    let (degree, n) = (2usize, 7usize);
    for secret in [0u64, 1, 17, 30] {
        let mut dealings = Vec::new();
        for a1 in 0..31u8 {
            for a2 in 0..31u8 {
                let shares = share(F31::new(secret), degree, n, &mut Script(vec![a1, a2], 0)).unwrap();
                dealings.push(shares);
            }
        }
        for i in 0..n {
            for j in i + 1..n {
                let mut seen = vec![false; 31 * 31];
                for d in &dealings {
                    let idx = (d[i].y.value() * 31 + d[j].y.value()) as usize;
                    assert!(!seen[idx], "view of holders {i},{j} repeats for secret {secret}");
                    seen[idx] = true;
                }
                assert!(seen.iter().all(|&s| s));
            }
        }
        for d in &dealings {
            assert_eq!(reconstruct(&d[2..5], degree), Ok(F31::new(secret)));
        }
    }
}

#[test]
fn sharing_consumes_entropy_and_propagates_its_failure() {
    type F31 = Mersenne64<5>;
    // The value 31 is rejected and redrawn, so this script yields 3 and 4.
    let shares = share(F31::new(9), 2, 4, &mut Script(vec![31, 3, 31, 31, 4], 0)).unwrap();
    assert_eq!(shares[0].y, F31::new(9 + 3 + 4));
    assert_eq!(shares[1].y, F31::new(9 + 3 * 2 + 4 * 4));
    // Running out of entropy is an error, never a weaker sharing.
    assert_eq!(
        share(F31::new(9), 2, 4, &mut Script(vec![3], 0)),
        Err(ShamirError::Entropy(EntropyError::SourceFailure))
    );
}

#[test]
fn invalid_parameters_are_rejected() {
    let mut rng = TestRng::new(25);
    let s = Fp61::new(5);
    assert_eq!(share(s, 4, 4, &mut rng), Err(ShamirError::InvalidParameters));
    assert_eq!(share(s, 0, 0, &mut rng), Err(ShamirError::InvalidParameters));
    assert_eq!(share(Mersenne64::<5>::new(1), 1, 31, &mut rng), Err(ShamirError::InvalidParameters));

    let shares = share(s, 2, 7, &mut rng).unwrap();
    assert_eq!(reconstruct(&shares[..2], 2), Err(ShamirError::NotEnoughShares));
    assert_eq!(reconstruct_robust(&shares[..2], 2), Err(ShamirError::NotEnoughShares));
    let mut dup = shares.clone();
    dup[1].x = dup[0].x;
    assert_eq!(reconstruct(&dup, 2), Err(ShamirError::InvalidParameters));
    let mut zero = shares.clone();
    zero[0].x = 0;
    assert_eq!(reconstruct_robust(&zero, 2), Err(ShamirError::InvalidParameters));
}
