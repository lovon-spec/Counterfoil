//! Fixed-size byte stores with explicit durability.

use itl_primitives::wipe::wipe_bytes;
use std::cell::RefCell;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::Path;
use std::rc::Rc;

/// A fixed-size region of bytes. Writes become durable only at [`sync`].
///
/// [`sync`]: BlockStore::sync
pub trait BlockStore {
    fn len(&self) -> u64;
    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()>;
    fn write_at(&mut self, offset: u64, data: &[u8]) -> io::Result<()>;
    /// Make every earlier write durable.
    fn sync(&mut self) -> io::Result<()>;

    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

fn check_range(len: u64, offset: u64, count: usize) -> io::Result<()> {
    match offset.checked_add(count as u64) {
        Some(end) if end <= len => Ok(()),
        _ => Err(io::Error::new(io::ErrorKind::UnexpectedEof, "access beyond the end of the store")),
    }
}

/// Overwrite a range with zeros.
pub fn zero_range<S: BlockStore + ?Sized>(store: &mut S, offset: u64, len: u64) -> io::Result<()> {
    const ZEROS: [u8; 4096] = [0; 4096];
    let mut done = 0;
    while done < len {
        let step = (len - done).min(ZEROS.len() as u64);
        store.write_at(offset + done, &ZEROS[..step as usize])?;
        done += step;
    }
    Ok(())
}

/// A store backed by a file or block device of fixed size.
pub struct FileStore {
    file: File,
    len: u64,
}

impl FileStore {
    pub fn open(path: &Path) -> io::Result<Self> {
        let file = OpenOptions::new().read(true).write(true).open(path)?;
        let len = file.metadata()?.len();
        Ok(Self { file, len })
    }
}

impl BlockStore for FileStore {
    fn len(&self) -> u64 {
        self.len
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        check_range(self.len, offset, buf.len())?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.read_exact(buf)
    }

    fn write_at(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        check_range(self.len, offset, data.len())?;
        self.file.seek(SeekFrom::Start(offset))?;
        self.file.write_all(data)
    }

    fn sync(&mut self) -> io::Result<()> {
        // On macOS this issues F_FULLFSYNC, which flushes the drive cache.
        self.file.sync_all()
    }
}

struct MemInner {
    durable: Vec<u8>,
    /// Writes since the last sync, oldest first.
    pending: Vec<(u64, Vec<u8>)>,
}

impl Drop for MemInner {
    fn drop(&mut self) {
        wipe_bytes(&mut self.durable);
        for (_, data) in self.pending.iter_mut() {
            wipe_bytes(data);
        }
    }
}

/// An in-memory store that models durability, for tests and simulation.
///
/// Clones share the same bytes, so a test can keep a handle to a store it has
/// given away, inspect it, and "pull the plug" with [`MemStore::crash`].
#[derive(Clone)]
pub struct MemStore(Rc<RefCell<MemInner>>);

impl MemStore {
    pub fn new(data: Vec<u8>) -> Self {
        Self(Rc::new(RefCell::new(MemInner { durable: data, pending: Vec::new() })))
    }

    /// The contents as a reader sees them, unsynced writes included.
    pub fn snapshot(&self) -> Vec<u8> {
        let inner = self.0.borrow();
        let mut data = inner.durable.clone();
        for (offset, bytes) in &inner.pending {
            data[*offset as usize..*offset as usize + bytes.len()].copy_from_slice(bytes);
        }
        data
    }

    /// Simulate power loss. Each unsynced write survives only if `keep`
    /// returns true for it; a real disk may persist any subset.
    pub fn crash(&self, mut keep: impl FnMut() -> bool) {
        let mut inner = self.0.borrow_mut();
        let pending = std::mem::take(&mut inner.pending);
        for (offset, mut bytes) in pending {
            if keep() {
                inner.durable[offset as usize..offset as usize + bytes.len()].copy_from_slice(&bytes);
            }
            wipe_bytes(&mut bytes);
        }
    }
}

impl BlockStore for MemStore {
    fn len(&self) -> u64 {
        self.0.borrow().durable.len() as u64
    }

    fn read_at(&mut self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let inner = self.0.borrow();
        check_range(inner.durable.len() as u64, offset, buf.len())?;
        let (start, end) = (offset as usize, offset as usize + buf.len());
        buf.copy_from_slice(&inner.durable[start..end]);
        for (w_offset, bytes) in &inner.pending {
            let (w_start, w_end) = (*w_offset as usize, *w_offset as usize + bytes.len());
            let (lo, hi) = (start.max(w_start), end.min(w_end));
            if lo < hi {
                buf[lo - start..hi - start].copy_from_slice(&bytes[lo - w_start..hi - w_start]);
            }
        }
        Ok(())
    }

    fn write_at(&mut self, offset: u64, data: &[u8]) -> io::Result<()> {
        let mut inner = self.0.borrow_mut();
        check_range(inner.durable.len() as u64, offset, data.len())?;
        inner.pending.push((offset, data.to_vec()));
        Ok(())
    }

    fn sync(&mut self) -> io::Result<()> {
        self.crash(|| true);
        Ok(())
    }
}
