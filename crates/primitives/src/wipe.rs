//! Erasure of secrets held in memory.

#![allow(unsafe_code)]

use core::fmt;
use core::ops::{Deref, DerefMut};
use core::sync::atomic::{compiler_fence, Ordering};

/// Overwrite a value with `zero` using a volatile write, so the store is not
/// removed as dead even when the value is about to be dropped.
#[inline]
pub fn wipe_value<T: Copy>(slot: &mut T, zero: T) {
    // SAFETY: `slot` is a valid, aligned, exclusive reference and `T: Copy`
    // has no drop glue, so overwriting it in place is sound.
    unsafe { core::ptr::write_volatile(slot, zero) };
    compiler_fence(Ordering::SeqCst);
}

/// Overwrite every element of a slice with `zero`.
pub fn wipe_slice<T: Copy>(slice: &mut [T], zero: T) {
    for slot in slice.iter_mut() {
        // SAFETY: as in `wipe_value`.
        unsafe { core::ptr::write_volatile(slot, zero) };
    }
    compiler_fence(Ordering::SeqCst);
}

/// Overwrite a byte buffer with zeros.
pub fn wipe_bytes(buf: &mut [u8]) {
    wipe_slice(buf, 0u8);
}

/// A heap buffer of secret bytes that is wiped when dropped and never printed.
///
/// The buffer has a fixed length. It cannot grow, because growing would copy
/// the contents and leave the old allocation unwiped.
pub struct SecretBytes(Box<[u8]>);

impl SecretBytes {
    pub fn zeroed(len: usize) -> Self {
        Self(vec![0u8; len].into_boxed_slice())
    }
}

impl Deref for SecretBytes {
    type Target = [u8];
    fn deref(&self) -> &[u8] {
        &self.0
    }
}

impl DerefMut for SecretBytes {
    fn deref_mut(&mut self) -> &mut [u8] {
        &mut self.0
    }
}

impl Drop for SecretBytes {
    fn drop(&mut self) {
        wipe_bytes(&mut self.0);
    }
}

impl fmt::Debug for SecretBytes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretBytes({} bytes, redacted)", self.0.len())
    }
}
