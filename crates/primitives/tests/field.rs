//! Field arithmetic against independent references: native `%` on wider
//! integers for the 64-bit fields, a double-and-add multiplier for Fp127, and
//! known answers computed with Python big integers.

use itl_primitives::{Field, Fp127, Fp61, Mersenne64};
use itl_testkit::TestRng;

fn check_mersenne64<const E: u32>() {
    type F<const E: u32> = Mersenne64<E>;
    let p = F::<E>::P;
    let pw = p as u128;
    let mut rng = TestRng::new(1000 + E as u64);

    // Reduction of arbitrary integers.
    let edges = [0, 1, 2, p - 1, p, p + 1, 2 * p, 2 * p + 1, 1 << E, u64::MAX, u64::MAX - 1, 1 << 63];
    for v in edges.into_iter().chain((0..20_000).map(|_| rng.next_u64())) {
        assert_eq!(F::<E>::new(v).value(), v % p, "reduce {v:#x} mod 2^{E}-1");
    }

    // Arithmetic. Small fields are checked exhaustively.
    let values: Vec<u64> = if p < 1000 {
        (0..p).collect()
    } else {
        let mut v = vec![0, 1, 2, 3, p - 1, p - 2, p / 2, p / 2 + 1];
        v.extend((0..200).map(|_| rng.below(p)));
        v
    };
    for &a in &values {
        let fa = F::<E>::new(a);
        assert_eq!((fa + -fa), F::<E>::ZERO);
        if a == 0 {
            assert_eq!(fa.inv(), F::<E>::ZERO);
        } else {
            assert_eq!(fa * fa.inv(), F::<E>::ONE);
        }
        for &b in &values {
            let fb = F::<E>::new(b);
            let (aw, bw) = (a as u128, b as u128);
            assert_eq!((fa + fb).value() as u128, (aw + bw) % pw);
            assert_eq!((fa - fb).value() as u128, (aw + pw - bw) % pw);
            assert_eq!((fa * fb).value() as u128, (aw * bw) % pw);
            assert_eq!(fa.ct_eq(fb), a == b);
        }
    }

    // Encodings.
    let n = F::<E>::BYTES;
    for &a in values.iter().take(50) {
        let fa = F::<E>::new(a);
        let bytes = fa.to_bytes_vec();
        assert_eq!(bytes.len(), n);
        assert_eq!(F::<E>::from_canonical_bytes(&bytes), Some(fa));
        assert_eq!(F::<E>::from_uniform_bytes(&bytes), Some(fa));
    }
    let modulus = &p.to_le_bytes()[..n];
    assert_eq!(F::<E>::from_canonical_bytes(modulus), None, "the modulus is not canonical");
    assert_eq!(F::<E>::from_uniform_bytes(modulus), None, "the modulus must be rejected");
    assert_eq!(F::<E>::from_canonical_bytes(&vec![0u8; n + 1]), None);
    if !E.is_multiple_of(8) {
        // Bits above the modulus width are ignored when sampling and
        // rejected when parsing.
        let high = vec![0xffu8; n];
        assert_eq!(F::<E>::from_canonical_bytes(&high), None);
        let mut one_high = vec![0u8; n];
        one_high[0] = 1;
        one_high[n - 1] |= 0x80;
        assert_eq!(F::<E>::from_uniform_bytes(&one_high), Some(F::<E>::ONE));
    }
    assert!(8 * F::<E>::CHUNK_BYTES < E as usize, "a chunk must always be below the modulus");
}

#[test]
fn mersenne64_all_supported_exponents() {
    check_mersenne64::<5>();
    check_mersenne64::<7>();
    check_mersenne64::<13>();
    check_mersenne64::<17>();
    check_mersenne64::<19>();
    check_mersenne64::<31>();
    check_mersenne64::<61>();
}

#[test]
fn fp61_known_answers() {
    let x = Fp61::new(0x1234_5678_90ab_cdef);
    let y = Fp61::new(0x0fed_cba9_8765_4321);
    assert_eq!((x * y).value(), 0x0b46_a895_4c12_0470);
    assert_eq!(x.inv().value(), 0x099c_7370_1ef6_48f5);
}

/// Multiplication mod 2^127 - 1 by double-and-add, sharing no code with the
/// limb-based implementation under test.
fn mulmod_reference(a: u128, b: u128) -> u128 {
    let p = Fp127::P;
    let mut r = 0u128;
    for i in (0..127).rev() {
        r = (r + r) % p;
        if (b >> i) & 1 == 1 {
            r = (r + a) % p;
        }
    }
    r
}

#[test]
fn fp127_known_answers() {
    let a = Fp127::new(0x7fff_ffff_ffff_ffff_ffff_ffff_ffff_cfc6);
    let b = Fp127::new(0x6a09_e667_f3bc_c908_b2fb_1366_ea95_7d3e);
    assert_eq!((a * b).value(), 0x0898_3527_5545_9b81_1275_6219_bd3b_553f);
    assert_eq!((a + b).value(), 0x6a09_e667_f3bc_c908_b2fb_1366_ea95_4d05);
    assert_eq!((a - b).value(), 0x15f6_1998_0c43_36f7_4d04_ec99_156a_5288);
    assert_eq!((b - a).value(), 0x6a09_e667_f3bc_c908_b2fb_1366_ea95_ad77);
    assert_eq!(b.inv().value(), 0x0bc3_1175_9ce8_58cd_e8e3_f4b9_c87f_c196);
    let minus_one = Fp127::new(Fp127::P - 1);
    assert_eq!(minus_one * minus_one, Fp127::ONE);
}

#[test]
fn fp127_against_reference() {
    let p = Fp127::P;
    let mut rng = TestRng::new(127);
    let mut values: Vec<u128> = vec![0, 1, 2, p - 1, p - 2, p / 2, p / 2 + 1, 1 << 64, (1 << 64) - 1, 1 << 126];
    for _ in 0..120 {
        let v = (rng.next_u64() as u128) << 64 | rng.next_u64() as u128;
        values.push(v % p);
    }
    for &a in &values {
        let fa = Fp127::new(a);
        assert_eq!(fa.value(), a);
        assert_eq!(fa + -fa, Fp127::ZERO);
        if a != 0 {
            assert_eq!(fa * fa.inv(), Fp127::ONE);
        }
        for &b in &values {
            let fb = Fp127::new(b);
            assert_eq!((fa * fb).value(), mulmod_reference(a, b), "{a:#x} * {b:#x}");
            // a + b < 2^128 because both are below 2^127.
            assert_eq!((fa + fb).value(), (a + b) % p);
            assert_eq!((fa - fb).value(), (a + p - b) % p);
            assert_eq!(fa.ct_eq(fb), a == b);
        }
    }
    // Reduction of arbitrary 128-bit integers.
    for v in [0, p, p + 1, u128::MAX, u128::MAX - 1, 1 << 127] {
        assert_eq!(Fp127::new(v).value(), v % p);
    }
}

#[test]
fn fp127_encodings() {
    let x = Fp127::new(0x0123_4567_89ab_cdef_0fed_cba9_8765_4321);
    let bytes = x.to_bytes_vec();
    assert_eq!(bytes, 0x0123_4567_89ab_cdef_0fed_cba9_8765_4321u128.to_le_bytes());
    assert_eq!(Fp127::from_canonical_bytes(&bytes), Some(x));
    assert_eq!(Fp127::from_canonical_bytes(&Fp127::P.to_le_bytes()), None);
    assert_eq!(Fp127::from_canonical_bytes(&u128::MAX.to_le_bytes()), None);
    assert_eq!(Fp127::from_canonical_bytes(&bytes[..15]), None);
    assert_eq!(Fp127::from_uniform_bytes(&Fp127::P.to_le_bytes()), None);
    assert_eq!(Fp127::from_uniform_bytes(&u128::MAX.to_le_bytes()), None, "top bit is masked, leaving P");
    assert_eq!(Fp127::from_uniform_bytes(&(1u128 << 127 | 5).to_le_bytes()), Some(Fp127::new(5)));
    assert_eq!(Fp127::from_chunk(&[0xff; 15]).value(), (1u128 << 120) - 1);
}
