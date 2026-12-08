//! Generating and laying out pad material for one relationship.
//!
//! This is the storage half of the key ceremony. Splitting the material
//! across independent shipments, tamper evidence and activation tests belong
//! to the ceremony tooling and are not here yet.

use crate::pad::{DirStores, RxPad, TxPad, ELEMENT_LEN};
use crate::record::RECORD_LEN;
use crate::store::{FileStore, MemStore};
use crate::PadError;
use itl_primitives::entropy::{sample_field, EntropyError, EntropySource};
use itl_primitives::wipe::{wipe_bytes, SecretBytes};
use itl_primitives::{Field, Fp127};
use std::fs;
use std::io::{self, Write};
use std::path::Path;

/// How much material one direction holds.
#[derive(Clone, Copy, Debug)]
pub struct Geometry {
    /// Hash keys, one per key epoch. At least one.
    pub keys: u64,
    /// One-time masks, one per frame that can ever be sent.
    pub masks: u64,
    /// Encryption pad bytes.
    pub enc_bytes: u64,
}

/// The key material of one direction. Wiped on drop.
pub struct DirectionMaterial {
    pub keys: Vec<u8>,
    pub masks: Vec<u8>,
    pub enc: Vec<u8>,
}

impl Drop for DirectionMaterial {
    fn drop(&mut self) {
        wipe_bytes(&mut self.keys);
        wipe_bytes(&mut self.masks);
        wipe_bytes(&mut self.enc);
    }
}

/// `count` uniform nonzero elements of GF(2^127 - 1) in canonical encoding.
///
/// Zero is excluded so that an erased slot can never pass for key material.
/// This moves each mask a statistical distance of 2^-127 from uniform.
fn nonzero_elements<R: EntropySource + ?Sized>(rng: &mut R, count: u64) -> Result<Vec<u8>, EntropyError> {
    let mut out = vec![0u8; (count * ELEMENT_LEN) as usize];
    for slot in out.chunks_mut(ELEMENT_LEN as usize) {
        let element = loop {
            let x: Fp127 = sample_field(rng)?;
            if !x.is_zero() {
                break x;
            }
        };
        element.write_bytes(slot);
    }
    Ok(out)
}

/// Draw the material for one direction from `rng`, which must be a physical
/// entropy source in any real deployment.
pub fn generate<R: EntropySource + ?Sized>(rng: &mut R, geometry: Geometry) -> Result<DirectionMaterial, EntropyError> {
    assert!(geometry.keys >= 1, "a direction needs at least one hash key");
    let keys = nonzero_elements(rng, geometry.keys)?;
    let masks = nonzero_elements(rng, geometry.masks)?;
    let mut enc = vec![0u8; geometry.enc_bytes as usize];
    rng.fill(&mut enc)?;
    Ok(DirectionMaterial { keys, masks, enc })
}

/// Which end of a direction an endpoint is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Sender,
    Receiver,
}

impl Role {
    fn prefix(self) -> &'static str {
        match self {
            Role::Sender => "tx",
            Role::Receiver => "rx",
        }
    }
}

/// In-memory stores holding one endpoint's copy of a direction.
pub fn mem_stores(material: &DirectionMaterial, role: Role) -> Result<DirStores<MemStore>, PadError> {
    let mut cursor = MemStore::new(vec![0u8; RECORD_LEN as usize]);
    match role {
        Role::Sender => TxPad::format_cursor(&mut cursor)?,
        Role::Receiver => RxPad::format_cursor(&mut cursor)?,
    }
    Ok(DirStores {
        cursor,
        keys: MemStore::new(material.keys.clone()),
        masks: MemStore::new(material.masks.clone()),
        enc: MemStore::new(material.enc.clone()),
    })
}

/// Write one endpoint's copy of a direction into `dir` as the files
/// `{tx,rx}.{cursor,keys,masks,enc}`.
pub fn write_files(dir: &Path, material: &DirectionMaterial, role: Role) -> Result<(), PadError> {
    let path = |name: &str| dir.join(format!("{}.{name}", role.prefix()));
    write_private(&path("keys"), &material.keys)?;
    write_private(&path("masks"), &material.masks)?;
    write_private(&path("enc"), &material.enc)?;
    write_private(&path("cursor"), &vec![0u8; RECORD_LEN as usize])?;
    // Make the directory entries durable too.
    #[cfg(unix)]
    fs::File::open(dir)?.sync_all()?;
    let mut cursor = FileStore::open(&path("cursor"))?;
    match role {
        Role::Sender => TxPad::format_cursor(&mut cursor)?,
        Role::Receiver => RxPad::format_cursor(&mut cursor)?,
    }
    Ok(())
}

/// Create a file readable by its owner only, and make its contents durable
/// before returning. Pad material that is still in the page cache when power
/// fails would come back as zeros.
fn write_private(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut options = fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut file = options.open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

/// Open the files written by [`write_files`].
pub fn open_files(dir: &Path, role: Role) -> io::Result<DirStores<FileStore>> {
    let open = |name: &str| FileStore::open(&dir.join(format!("{}.{name}", role.prefix())));
    Ok(DirStores { cursor: open("cursor")?, keys: open("keys")?, masks: open("masks")?, enc: open("enc")? })
}

/// The secret two validators share for fingerprinting broadcast contents
/// (see `docs/consensus.md`): one uniform nonzero element of GF(2^127 - 1),
/// the same at both ends of the relationship. It lives in the file `fp.key`
/// next to the relationship's pads and is wiped from memory on drop.
///
/// Unlike pad, it is not consumed: fingerprints travel encrypted, so the key
/// is reused until the relationship is re-keyed.
pub struct FingerprintKey(SecretBytes);

const FINGERPRINT_FILE: &str = "fp.key";

impl FingerprintKey {
    pub fn generate<R: EntropySource + ?Sized>(rng: &mut R) -> Result<Self, EntropyError> {
        let mut element = nonzero_elements(rng, 1)?;
        let mut key = SecretBytes::zeroed(ELEMENT_LEN as usize);
        key.copy_from_slice(&element);
        wipe_bytes(&mut element);
        Ok(Self(key))
    }

    /// The key as a field element.
    pub fn element(&self) -> Fp127 {
        Fp127::from_canonical_bytes(&self.0).expect("checked when the key was created or read")
    }

    /// Store the key in `dir`, readable by its owner only.
    pub fn write(&self, dir: &Path) -> io::Result<()> {
        write_private(&dir.join(FINGERPRINT_FILE), &self.0)
    }

    /// Load the key from `dir`. A missing, short, non-canonical or zero key
    /// is refused: a zero key would make every fingerprint zero.
    pub fn read(dir: &Path) -> Result<Self, PadError> {
        let mut bytes = fs::read(dir.join(FINGERPRINT_FILE))?;
        let valid = Fp127::from_canonical_bytes(&bytes).is_some_and(|x| !x.is_zero());
        let mut key = SecretBytes::zeroed(ELEMENT_LEN as usize);
        if valid {
            key.copy_from_slice(&bytes);
        }
        wipe_bytes(&mut bytes);
        if valid {
            Ok(Self(key))
        } else {
            Err(PadError::Corrupt("fingerprint key is missing, erased or invalid"))
        }
    }
}
