//! Information-theoretic primitives.
//!
//! Nothing in this crate relies on a computational hardness assumption. There
//! are no ciphers, no cryptographic hashes, no signatures, no key exchange and
//! no seed stretching. Every secret bit comes from an [`entropy::EntropySource`].
//!
//! The crate has no dependencies. The only `unsafe` is the volatile write in
//! [`wipe`], which stops the compiler from eliding the erasure of secrets.

#![deny(unsafe_code)]

pub mod entropy;
pub mod field;
pub mod mac;
pub mod otp;
pub mod shamir;
pub mod wipe;

pub use field::{Field, Fp127, Fp61, Mersenne64};
