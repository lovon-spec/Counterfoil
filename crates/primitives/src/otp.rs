//! One-time pad.
//!
//! The pad store, not this module, guarantees that pad bytes are never used
//! twice. Message length is not hidden; callers pad messages to size classes
//! where length is sensitive.

use core::fmt;

#[derive(Debug, PartialEq, Eq)]
pub struct LengthMismatch;

impl fmt::Display for LengthMismatch {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("one-time pad and message lengths differ")
    }
}

impl std::error::Error for LengthMismatch {}

/// XOR `pad` into `data`. Encryption and decryption are the same operation.
/// The pad must be exactly as long as the data; a short pad is an error, never
/// a partial encryption.
pub fn apply(data: &mut [u8], pad: &[u8]) -> Result<(), LengthMismatch> {
    if data.len() != pad.len() {
        return Err(LengthMismatch);
    }
    for (d, p) in data.iter_mut().zip(pad) {
        *d ^= *p;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_length_check() {
        let pad = [0x5au8, 0xff, 0x00, 0x13];
        let mut msg = *b"abcd";
        apply(&mut msg, &pad).unwrap();
        assert_eq!(msg, [b'a' ^ 0x5a, b'b' ^ 0xff, b'c', b'd' ^ 0x13]);
        apply(&mut msg, &pad).unwrap();
        assert_eq!(&msg, b"abcd");

        let mut short = *b"abc";
        assert_eq!(apply(&mut short, &pad), Err(LengthMismatch));
        assert_eq!(&short, b"abc", "a failed call must not touch the data");
    }
}
