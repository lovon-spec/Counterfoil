//! Where a deployment keeps its key material, and how to create it.
//!
//! ```text
//! <root>/validator-<i>/peer-<j>/      pads and fingerprint key shared with validator j
//! <root>/validator-<i>/client-<a>/    pads shared with the client of account a
//! <root>/client-<a>/validator-<i>/    the client's copy of the same
//! ```
//!
//! Each directory holds `{tx,rx}.{cursor,keys,masks,enc}`; validator pairs
//! also hold `fp.key`. In a real deployment each party generates its side
//! and ships the counterpart by courier; here one function writes the lot,
//! which is what a test or a single-machine demonstration needs.

use crate::NodeError;
use itl_ledger::AccountId;
use itl_pad::channel::{Channel, ChannelConfig};
use itl_pad::pad::{PadConfig, RxPad, TxPad};
use itl_pad::provision::{generate, open_files, write_files, FingerprintKey, Geometry, Role};
use itl_pad::store::FileStore;
use itl_primitives::entropy::EntropySource;
use std::fs;
use std::path::{Path, PathBuf};

/// Cursor reservation sizes, the same at both ends of every relationship.
/// A reservation costs a sync of the pad files, so the chunks are large; a
/// restart abandons at most two chunks of masks and one of encryption pad.
pub const PAD_CONFIG: PadConfig = PadConfig { seq_chunk: 1024, enc_chunk: 64 * 1024 };

pub fn validator_peer_dir(root: &Path, validator: u32, peer: u32) -> PathBuf {
    root.join(format!("validator-{validator}")).join(format!("peer-{peer}"))
}

pub fn validator_state_dir(root: &Path, validator: u32) -> PathBuf {
    root.join(format!("validator-{validator}")).join("state")
}

pub fn validator_client_dir(root: &Path, validator: u32, account: AccountId) -> PathBuf {
    root.join(format!("validator-{validator}")).join(format!("client-{account}"))
}

pub fn client_validator_dir(root: &Path, account: AccountId, validator: u32) -> PathBuf {
    root.join(format!("client-{account}")).join(format!("validator-{validator}"))
}

/// How much pad each kind of relationship gets, per direction.
#[derive(Clone, Copy, Debug)]
pub struct Sizes {
    pub validator: Geometry,
    pub client: Geometry,
}

/// Write both ends of one relationship.
fn provision_pair<R: EntropySource + ?Sized>(a: &Path, b: &Path, geometry: Geometry, rng: &mut R) -> Result<(), NodeError> {
    fs::create_dir_all(a)?;
    fs::create_dir_all(b)?;
    let a_to_b = generate(rng, geometry)?;
    let b_to_a = generate(rng, geometry)?;
    write_files(a, &a_to_b, Role::Sender)?;
    write_files(a, &b_to_a, Role::Receiver)?;
    write_files(b, &b_to_a, Role::Sender)?;
    write_files(b, &a_to_b, Role::Receiver)?;
    Ok(())
}

/// Create the key material of a whole deployment under `root`: pads and a
/// fingerprint key for every pair of the `n` validators, and pads between
/// every client account and every validator. `rng` must be a physical
/// entropy source anywhere but in a test.
pub fn provision<R: EntropySource + ?Sized>(
    root: &Path,
    n: u32,
    clients: &[AccountId],
    sizes: &Sizes,
    rng: &mut R,
) -> Result<(), NodeError> {
    for i in 0..n {
        provision_validator(root, i, n, clients, sizes, rng)?;
    }
    Ok(())
}

/// The part of [`provision`] that belongs to validator `i`: its
/// relationships with every higher-numbered validator and with every client.
/// The parts for different validators touch different directories, so they
/// can run at the same time, each with its own entropy source.
pub fn provision_validator<R: EntropySource + ?Sized>(
    root: &Path,
    i: u32,
    n: u32,
    clients: &[AccountId],
    sizes: &Sizes,
    rng: &mut R,
) -> Result<(), NodeError> {
    for j in i + 1..n {
        let (a, b) = (validator_peer_dir(root, i, j), validator_peer_dir(root, j, i));
        provision_pair(&a, &b, sizes.validator, rng)?;
        let key = FingerprintKey::generate(rng)?;
        key.write(&a)?;
        key.write(&b)?;
    }
    for &account in clients {
        provision_pair(&validator_client_dir(root, i, account), &client_validator_dir(root, account, i), sizes.client, rng)?;
    }
    Ok(())
}

/// Open the channel stored in `dir` between party `local` and party `peer`.
pub fn open_channel(dir: &Path, local: u32, peer: u32) -> Result<Channel<FileStore>, NodeError> {
    let tx = TxPad::open(open_files(dir, Role::Sender)?, PAD_CONFIG)?;
    let rx = RxPad::open(open_files(dir, Role::Receiver)?, PAD_CONFIG)?;
    Ok(Channel::new(local, peer, tx, rx, ChannelConfig::default()))
}
