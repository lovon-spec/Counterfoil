//! Prime fields with Mersenne moduli.
//!
//! Three fields are used:
//!
//! * [`Fp127`] (p = 2^127 - 1) for Wegman-Carter authentication.
//! * [`Fp61`] (p = 2^61 - 1) for Shamir sharing and MPC.
//! * `Mersenne64<13>` (p = 8191), a toy field that tests use to enumerate
//!   every key and check security bounds exactly. Never use it for security.
//!
//! Addition, subtraction, multiplication, negation, inversion and
//! [`Field::ct_eq`] are branch-free and use no secret-dependent table lookups.
//! They rely on the target's integer multiply being constant-time, which holds
//! on x86-64 and AArch64. `==` on field elements is for public values and
//! tests; compare secrets with [`Field::ct_eq`].

use core::fmt;
use core::ops::{Add, AddAssign, Mul, MulAssign, Neg, Sub, SubAssign};

/// A prime field element in canonical form (always below the modulus).
pub trait Field:
    Copy
    + Eq
    + fmt::Debug
    + Default
    + Add<Output = Self>
    + Sub<Output = Self>
    + Mul<Output = Self>
    + Neg<Output = Self>
    + AddAssign
    + SubAssign
    + MulAssign
    + 'static
{
    const ZERO: Self;
    const ONE: Self;
    /// The prime modulus.
    const MODULUS: u128;
    /// Bit length of the modulus.
    const BITS: u32;
    /// Length of the canonical little-endian encoding.
    const BYTES: usize;
    /// The largest number of whole bytes whose every value is below the
    /// modulus. Byte strings are packed into field elements this many bytes
    /// at a time.
    const CHUNK_BYTES: usize;

    /// Reduce an integer into the field in constant time.
    fn from_u64(v: u64) -> Self;

    /// Read at most [`Self::CHUNK_BYTES`] little-endian bytes as an element.
    /// For a fixed length this is injective.
    fn from_chunk(chunk: &[u8]) -> Self;

    /// Write the canonical encoding. `out.len()` must equal [`Self::BYTES`].
    fn write_bytes(self, out: &mut [u8]);

    /// Parse a canonical encoding. Rejects values at or above the modulus.
    /// Variable-time; intended for data that is public or about to be checked.
    fn from_canonical_bytes(bytes: &[u8]) -> Option<Self>;

    /// One step of rejection sampling: map [`Self::BYTES`] uniform bytes to a
    /// uniform element, or `None` if the draw must be discarded.
    fn from_uniform_bytes(bytes: &[u8]) -> Option<Self>;

    /// Constant-time equality.
    fn ct_eq(self, other: Self) -> bool;

    fn is_zero(self) -> bool {
        self.ct_eq(Self::ZERO)
    }

    /// Raise to a public exponent. Timing depends on the exponent only.
    fn pow(self, mut exp: u128) -> Self {
        let mut base = self;
        let mut acc = Self::ONE;
        while exp != 0 {
            if exp & 1 == 1 {
                acc *= base;
            }
            base *= base;
            exp >>= 1;
        }
        acc
    }

    /// Multiplicative inverse by Fermat's little theorem. The inverse of zero
    /// is defined as zero.
    fn inv(self) -> Self {
        self.pow(Self::MODULUS - 2)
    }

    fn to_bytes_vec(self) -> Vec<u8> {
        let mut out = vec![0u8; Self::BYTES];
        self.write_bytes(&mut out);
        out
    }
}

macro_rules! impl_assign_ops {
    ([$($gen:tt)*] $ty:ty) => {
        impl<$($gen)*> AddAssign for $ty {
            #[inline]
            fn add_assign(&mut self, rhs: Self) {
                *self = *self + rhs;
            }
        }
        impl<$($gen)*> SubAssign for $ty {
            #[inline]
            fn sub_assign(&mut self, rhs: Self) {
                *self = *self - rhs;
            }
        }
        impl<$($gen)*> MulAssign for $ty {
            #[inline]
            fn mul_assign(&mut self, rhs: Self) {
                *self = *self * rhs;
            }
        }
        impl<$($gen)*> Neg for $ty {
            type Output = Self;
            #[inline]
            fn neg(self) -> Self {
                Self::ZERO - self
            }
        }
    };
}

// ---------------------------------------------------------------------------
// GF(2^E - 1) for E <= 61
// ---------------------------------------------------------------------------

/// The field GF(2^E - 1) for a Mersenne exponent `E` of at most 61.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Mersenne64<const E: u32>(u64);

/// GF(2^61 - 1), the secret-sharing and MPC field.
pub type Fp61 = Mersenne64<61>;

impl<const E: u32> Mersenne64<E> {
    /// The modulus 2^E - 1. Using an unsupported exponent fails to compile.
    pub const P: u64 = {
        assert!(
            matches!(E, 5 | 7 | 13 | 17 | 19 | 31 | 61),
            "2^E - 1 must be a Mersenne prime with E <= 61"
        );
        (1u64 << E) - 1
    };

    /// Folds needed to bring any u64 down to at most P.
    const FOLDS: u32 = 64 / E + 1;

    /// Map `s` in `[0, 2P)` to `[0, P)` without branching.
    #[inline(always)]
    const fn cond_sub(s: u64) -> u64 {
        let t = s.wrapping_sub(Self::P);
        // All ones when the subtraction borrowed, that is when s < P.
        let borrow = (t >> 63).wrapping_neg();
        (s & borrow) | (t & !borrow)
    }

    /// Reduce an integer into the field in constant time.
    pub const fn new(v: u64) -> Self {
        let mut v = v;
        let mut i = 0;
        while i < Self::FOLDS {
            v = (v & Self::P) + (v >> E);
            i += 1;
        }
        Self(Self::cond_sub(v))
    }

    /// The canonical representative in `[0, P)`.
    pub const fn value(self) -> u64 {
        self.0
    }
}

impl<const E: u32> Add for Mersenne64<E> {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        Self(Self::cond_sub(self.0 + rhs.0))
    }
}

impl<const E: u32> Sub for Mersenne64<E> {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        let t = self.0.wrapping_sub(rhs.0);
        let borrow = (t >> 63).wrapping_neg();
        Self(t.wrapping_add(Self::P & borrow))
    }
}

impl<const E: u32> Mul for Mersenne64<E> {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        // prod <= (P-1)^2, so hi <= P-1 and lo <= P: the sum is below 2P.
        let prod = (self.0 as u128) * (rhs.0 as u128);
        let lo = (prod as u64) & Self::P;
        let hi = (prod >> E) as u64;
        Self(Self::cond_sub(lo + hi))
    }
}

impl_assign_ops!([const E: u32] Mersenne64<E>);

impl<const E: u32> Field for Mersenne64<E> {
    const ZERO: Self = Self(0);
    const ONE: Self = Self(1);
    const MODULUS: u128 = Self::P as u128;
    const BITS: u32 = E;
    const BYTES: usize = E.div_ceil(8) as usize;
    const CHUNK_BYTES: usize = ((E - 1) / 8) as usize;

    fn from_u64(v: u64) -> Self {
        Self::new(v)
    }

    fn from_chunk(chunk: &[u8]) -> Self {
        assert!(chunk.len() <= Self::CHUNK_BYTES);
        let mut buf = [0u8; 8];
        buf[..chunk.len()].copy_from_slice(chunk);
        Self(u64::from_le_bytes(buf))
    }

    fn write_bytes(self, out: &mut [u8]) {
        out.copy_from_slice(&self.0.to_le_bytes()[..Self::BYTES]);
    }

    fn from_canonical_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::BYTES {
            return None;
        }
        let mut buf = [0u8; 8];
        buf[..bytes.len()].copy_from_slice(bytes);
        let v = u64::from_le_bytes(buf);
        (v < Self::P).then_some(Self(v))
    }

    fn from_uniform_bytes(bytes: &[u8]) -> Option<Self> {
        if bytes.len() != Self::BYTES {
            return None;
        }
        let mut buf = [0u8; 8];
        buf[..bytes.len()].copy_from_slice(bytes);
        // E uniform bits give a uniform value in [0, P]; only P is discarded.
        let v = u64::from_le_bytes(buf) & Self::P;
        (v != Self::P).then_some(Self(v))
    }

    #[inline]
    fn ct_eq(self, other: Self) -> bool {
        let x = self.0 ^ other.0;
        ((x | x.wrapping_neg()) >> 63) == 0
    }
}

impl<const E: u32> fmt::Debug for Mersenne64<E> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}

// ---------------------------------------------------------------------------
// GF(2^127 - 1)
// ---------------------------------------------------------------------------

/// GF(2^127 - 1), the authentication field.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct Fp127(u128);

impl Fp127 {
    pub const P: u128 = (1u128 << 127) - 1;

    /// Map `s` in `[0, 2P)` to `[0, P)` without branching.
    #[inline(always)]
    const fn cond_sub(s: u128) -> u128 {
        let t = s.wrapping_sub(Self::P);
        let borrow = (t >> 127).wrapping_neg();
        (s & borrow) | (t & !borrow)
    }

    /// Reduce an integer into the field in constant time.
    pub const fn new(v: u128) -> Self {
        Self(Self::cond_sub((v & Self::P) + (v >> 127)))
    }

    /// The canonical representative in `[0, P)`.
    pub const fn value(self) -> u128 {
        self.0
    }
}

impl Add for Fp127 {
    type Output = Self;
    #[inline]
    fn add(self, rhs: Self) -> Self {
        // Both operands are below 2^127, so the sum fits in 128 bits.
        Self(Self::cond_sub(self.0 + rhs.0))
    }
}

impl Sub for Fp127 {
    type Output = Self;
    #[inline]
    fn sub(self, rhs: Self) -> Self {
        let t = self.0.wrapping_sub(rhs.0);
        let borrow = (t >> 127).wrapping_neg();
        Self(t.wrapping_add(Self::P & borrow))
    }
}

impl Mul for Fp127 {
    type Output = Self;
    #[inline]
    fn mul(self, rhs: Self) -> Self {
        // Schoolbook multiply on 64-bit limbs into a 254-bit product hi:lo.
        let (a0, a1) = (self.0 as u64 as u128, self.0 >> 64);
        let (b0, b1) = (rhs.0 as u64 as u128, rhs.0 >> 64);
        let p00 = a0 * b0;
        let p01 = a0 * b1; // < 2^127 because b1 < 2^63
        let p10 = a1 * b0; // < 2^127 because a1 < 2^63
        let p11 = a1 * b1; // < 2^126
        let mid = p01 + p10; // < 2^128
        let (lo, carry) = p00.overflowing_add(mid << 64);
        let hi = p11 + (mid >> 64) + carry as u128;
        // 2^127 = 1 (mod P): add the low 127 bits to everything above them.
        // The product is at most (P-1)^2, so the high part is at most P-1
        // and the sum is below 2P.
        let low = lo & Self::P;
        let high = (hi << 1) | (lo >> 127);
        Self(Self::cond_sub(low + high))
    }
}

impl_assign_ops!([] Fp127);

impl Field for Fp127 {
    const ZERO: Self = Self(0);
    const ONE: Self = Self(1);
    const MODULUS: u128 = Self::P;
    const BITS: u32 = 127;
    const BYTES: usize = 16;
    const CHUNK_BYTES: usize = 15;

    fn from_u64(v: u64) -> Self {
        Self(v as u128)
    }

    fn from_chunk(chunk: &[u8]) -> Self {
        assert!(chunk.len() <= Self::CHUNK_BYTES);
        let mut buf = [0u8; 16];
        buf[..chunk.len()].copy_from_slice(chunk);
        Self(u128::from_le_bytes(buf))
    }

    fn write_bytes(self, out: &mut [u8]) {
        out.copy_from_slice(&self.0.to_le_bytes());
    }

    fn from_canonical_bytes(bytes: &[u8]) -> Option<Self> {
        let v = u128::from_le_bytes(bytes.try_into().ok()?);
        (v < Self::P).then_some(Self(v))
    }

    fn from_uniform_bytes(bytes: &[u8]) -> Option<Self> {
        let v = u128::from_le_bytes(bytes.try_into().ok()?) & Self::P;
        (v != Self::P).then_some(Self(v))
    }

    #[inline]
    fn ct_eq(self, other: Self) -> bool {
        let x = self.0 ^ other.0;
        ((x | x.wrapping_neg()) >> 127) == 0
    }
}

impl fmt::Debug for Fp127 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:#x}", self.0)
    }
}
