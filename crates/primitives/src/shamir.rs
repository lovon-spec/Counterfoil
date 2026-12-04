//! Shamir secret sharing with error-correcting reconstruction.
//!
//! A secret is the constant term of a polynomial of degree `d` whose other
//! coefficients are uniform. Party `i` (numbered from 1) holds the evaluation
//! at `x = i`. Any `d + 1` shares determine the secret; any `d` shares are
//! jointly uniform and reveal nothing about it.
//!
//! [`reconstruct_robust`] decodes with the Berlekamp-Welch algorithm. From `m`
//! shares it corrects up to `(m - d - 1) / 2` wrong ones, so with
//! `m = 3d + 1` it tolerates `d` bad shares, and with `m = 4d + 1` it
//! tolerates `d` bad shares while a further `d` are missing.
//!
//! Sharing and plain interpolation are constant-time in the secret. Robust
//! decoding is not: its control flow depends on which shares are wrong. Use
//! it for values that are being opened or whose error pattern is not secret.

use crate::entropy::{sample_field, EntropyError, EntropySource};
use crate::field::Field;
use crate::wipe::wipe_slice;
use core::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Share<F: Field> {
    /// Evaluation point, the 1-based index of the holder.
    pub x: u32,
    pub y: F,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShamirError {
    /// Degree, share count or evaluation points are unusable.
    InvalidParameters,
    /// Fewer than `degree + 1` shares.
    NotEnoughShares,
    /// The shares do not lie on one polynomial of the stated degree.
    Inconsistent,
    /// More shares are wrong than the decoder can correct.
    TooManyErrors,
    Entropy(EntropyError),
}

impl fmt::Display for ShamirError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self:?}")
    }
}

impl std::error::Error for ShamirError {}

impl From<EntropyError> for ShamirError {
    fn from(e: EntropyError) -> Self {
        ShamirError::Entropy(e)
    }
}

/// The result of robust reconstruction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded<F: Field> {
    pub secret: F,
    /// Coefficients of the sharing polynomial, constant term first.
    pub polynomial: Vec<F>,
    /// Evaluation points of the shares that did not lie on the polynomial.
    /// These identify misbehaving parties.
    pub bad_shares: Vec<u32>,
}

/// Split `secret` into `n` shares with reconstruction threshold `degree + 1`.
pub fn share<F: Field, R: EntropySource + ?Sized>(
    secret: F,
    degree: usize,
    n: usize,
    rng: &mut R,
) -> Result<Vec<Share<F>>, ShamirError> {
    if n == 0 || degree >= n || n as u128 >= F::MODULUS || n > u32::MAX as usize {
        return Err(ShamirError::InvalidParameters);
    }
    let mut coeffs = Vec::with_capacity(degree + 1);
    coeffs.push(secret);
    for _ in 0..degree {
        match sample_field::<F, R>(rng) {
            Ok(c) => coeffs.push(c),
            Err(e) => {
                wipe_slice(&mut coeffs, F::ZERO);
                return Err(e.into());
            }
        }
    }
    let shares = (1..=n).map(|x| Share { x: x as u32, y: eval(&coeffs, F::from_u64(x as u64)) }).collect();
    wipe_slice(&mut coeffs, F::ZERO);
    Ok(shares)
}

/// Reconstruct from shares that are all expected to be correct. Every share
/// beyond the first `degree + 1` is checked against the polynomial, so a
/// wrong share is detected, though not located.
pub fn reconstruct<F: Field>(shares: &[Share<F>], degree: usize) -> Result<F, ShamirError> {
    let mut points = to_points(shares, degree)?;
    let mut poly = interpolate(&points[..degree + 1]);
    let mut consistent = true;
    for &(x, y) in &points[degree + 1..] {
        consistent &= eval(&poly, x).ct_eq(y);
    }
    let secret = poly[0];
    wipe_slice(&mut poly, F::ZERO);
    wipe_slice(&mut points, (F::ZERO, F::ZERO));
    if consistent {
        Ok(secret)
    } else {
        Err(ShamirError::Inconsistent)
    }
}

/// Reconstruct while correcting up to `(shares.len() - degree - 1) / 2` wrong
/// shares. The caller must ensure that no more than that many can be wrong;
/// beyond it the result is an error or, undetectably, a different polynomial.
pub fn reconstruct_robust<F: Field>(
    shares: &[Share<F>],
    degree: usize,
) -> Result<Decoded<F>, ShamirError> {
    let points = to_points(shares, degree)?;
    let max_errors = (points.len() - degree - 1) / 2;

    // Common case: nothing is wrong.
    let candidate = interpolate(&points[..degree + 1]);
    let polynomial = if points.iter().all(|&(x, y)| eval(&candidate, x) == y) {
        candidate
    } else if max_errors == 0 {
        return Err(ShamirError::TooManyErrors);
    } else {
        berlekamp_welch(&points, degree, max_errors).ok_or(ShamirError::TooManyErrors)?
    };

    let bad_shares: Vec<u32> = shares
        .iter()
        .zip(&points)
        .filter(|(_, &(x, y))| eval(&polynomial, x) != y)
        .map(|(s, _)| s.x)
        .collect();
    if bad_shares.len() > max_errors {
        return Err(ShamirError::TooManyErrors);
    }
    Ok(Decoded { secret: polynomial[0], polynomial, bad_shares })
}

/// Validate shares and convert evaluation points into the field.
fn to_points<F: Field>(shares: &[Share<F>], degree: usize) -> Result<Vec<(F, F)>, ShamirError> {
    if shares.len() < degree + 1 {
        return Err(ShamirError::NotEnoughShares);
    }
    let mut seen = std::collections::BTreeSet::new();
    for s in shares {
        if s.x == 0 || s.x as u128 >= F::MODULUS || !seen.insert(s.x) {
            return Err(ShamirError::InvalidParameters);
        }
    }
    Ok(shares.iter().map(|s| (F::from_u64(s.x as u64), s.y)).collect())
}

/// Evaluate a polynomial (constant term first) by Horner's rule.
fn eval<F: Field>(coeffs: &[F], x: F) -> F {
    let mut acc = F::ZERO;
    for &c in coeffs.iter().rev() {
        acc = acc * x + c;
    }
    acc
}

/// The unique polynomial of degree below `points.len()` through `points`.
/// The x-coordinates must be distinct.
fn interpolate<F: Field>(points: &[(F, F)]) -> Vec<F> {
    let m = points.len();
    // master(x) = product of (x - x_i), degree m.
    let mut master = vec![F::ZERO; m + 1];
    master[0] = F::ONE;
    for (i, &(xi, _)) in points.iter().enumerate() {
        for j in (0..=i).rev() {
            let c = master[j];
            master[j + 1] += c;
            master[j] = F::ZERO - c * xi;
        }
    }
    let mut result = vec![F::ZERO; m];
    let mut basis = vec![F::ZERO; m];
    for &(xi, yi) in points {
        // basis(x) = master(x) / (x - x_i) by synthetic division.
        let mut carry = F::ZERO;
        for j in (0..m).rev() {
            carry = master[j + 1] + carry * xi;
            basis[j] = carry;
        }
        let scale = yi * eval(&basis, xi).inv();
        for j in 0..m {
            result[j] += basis[j] * scale;
        }
    }
    wipe_slice(&mut basis, F::ZERO);
    result
}

/// Berlekamp-Welch decoding.
///
/// Find a monic error locator `E` of degree `e` and a polynomial `Q` of degree
/// at most `d + e` with `Q(x_i) = y_i E(x_i)` at every point. If at most `e`
/// points are wrong, every solution satisfies `Q = P E` for the true `P`.
fn berlekamp_welch<F: Field>(points: &[(F, F)], d: usize, e: usize) -> Option<Vec<F>> {
    let q_len = d + e + 1;
    let unknowns = q_len + e;
    // Row i:  sum_j Q_j x_i^j  -  y_i sum_{j<e} E_j x_i^j  =  y_i x_i^e
    let mut rows: Vec<Vec<F>> = Vec::with_capacity(points.len());
    for &(x, y) in points {
        let mut row = Vec::with_capacity(unknowns + 1);
        let mut power = F::ONE;
        for _ in 0..q_len {
            row.push(power);
            power *= x;
        }
        let mut power = F::ONE;
        for _ in 0..e {
            row.push(F::ZERO - y * power);
            power *= x;
        }
        row.push(y * power);
        rows.push(row);
    }
    let solution = solve(rows, unknowns)?;

    let q = &solution[..q_len];
    let mut locator = solution[q_len..].to_vec();
    locator.push(F::ONE);
    divide_exact(q, &locator)
}

/// Solve a linear system given as augmented rows. Free variables are set to
/// zero. Returns `None` if the system is inconsistent.
#[allow(clippy::needless_range_loop)] // the elimination step reads one row while writing another
fn solve<F: Field>(mut a: Vec<Vec<F>>, unknowns: usize) -> Option<Vec<F>> {
    let rows = a.len();
    let mut pivots = Vec::with_capacity(unknowns);
    let mut r = 0;
    for c in 0..unknowns {
        if r == rows {
            break;
        }
        let Some(p) = (r..rows).find(|&i| !a[i][c].is_zero()) else { continue };
        a.swap(r, p);
        let inv = a[r][c].inv();
        for v in &mut a[r][c..=unknowns] {
            *v *= inv;
        }
        for i in 0..rows {
            if i != r && !a[i][c].is_zero() {
                let factor = a[i][c];
                for j in c..=unknowns {
                    let t = a[r][j] * factor;
                    a[i][j] -= t;
                }
            }
        }
        pivots.push(c);
        r += 1;
    }
    if a[r..].iter().any(|row| !row[unknowns].is_zero()) {
        return None;
    }
    let mut x = vec![F::ZERO; unknowns];
    for (i, &c) in pivots.iter().enumerate() {
        x[c] = a[i][unknowns];
    }
    Some(x)
}

/// Divide by a monic polynomial, returning the quotient only if the remainder
/// is zero.
fn divide_exact<F: Field>(numerator: &[F], monic: &[F]) -> Option<Vec<F>> {
    let dd = monic.len() - 1;
    if numerator.len() <= dd {
        return None;
    }
    let mut rem = numerator.to_vec();
    let mut quotient = vec![F::ZERO; numerator.len() - dd];
    for i in (0..quotient.len()).rev() {
        let c = rem[i + dd];
        quotient[i] = c;
        for (j, &m) in monic.iter().enumerate() {
            rem[i + j] -= c * m;
        }
    }
    rem.iter().all(|c| c.is_zero()).then_some(quotient)
}
