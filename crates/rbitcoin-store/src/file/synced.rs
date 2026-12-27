//! Proof that a data sync returned `Ok`.

use super::{Ordering, StoreError, TableFile};

/// `file` was synced and the sync returned `Ok`, or [`TableFile::flush_synced`]
/// found no write waiting for one.
///
/// Whatever names bytes in a file (a length, a marker, a commit, a slot)
/// takes this value, so the sync cannot be left out or moved below the write
/// that depends on it. Only the sync functions of [`TableFile`] make one.
///
/// It proves that a sync came before the write that takes it, and nothing
/// else. It does not expire: a write to the file after the sync leaves the
/// value usable, and those bytes are not covered. So take it right after the
/// last write it has to cover. It does not check offsets or contents.
///
/// ```
/// use rbitcoin_store::file::TableFile;
/// fn synced(f: &TableFile) -> Result<(), rbitcoin_store::StoreError> {
///     f.sync_data_only()?.publish_len()?;
///     Ok(())
/// }
/// ```
///
/// A length needs the proof:
///
/// ```compile_fail
/// use rbitcoin_store::file::TableFile;
/// fn unsynced(f: &TableFile) -> Result<(), rbitcoin_store::StoreError> {
///     f.publish_len()?;
///     Ok(())
/// }
/// ```
///
/// and nothing outside the sync functions can make one:
///
/// ```compile_fail
/// use rbitcoin_store::file::{Synced, TableFile};
/// fn forged(f: &TableFile) -> Synced<'_> {
///     Synced { file: f, end: f.logical_len() }
/// }
/// ```
pub struct Synced<'f> {
    file: &'f TableFile,
    end: u64,
}

impl std::fmt::Debug for Synced<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Synced")
            .field("file", &self.file.path())
            .field("end", &self.end)
            .finish()
    }
}

/// [`Synced`] without its file, for a proof that has to outlive a borrow or
/// covers a plain [`std::fs::File`].
#[derive(Debug)]
pub struct Landed(());

impl Landed {
    pub(super) fn new() -> Self {
        Self(())
    }
}

/// A directory sync returned `Ok`. On Windows there is none to run.
#[derive(Debug)]
pub(crate) struct DirSynced(());

impl DirSynced {
    pub(super) fn new() -> Self {
        Self(())
    }
}

impl<'f> Synced<'f> {
    /// `end` is the published length read before the sync started.
    pub(super) fn new(file: &'f TableFile, end: u64) -> Self {
        Self { file, end }
    }

    pub fn file(&self) -> &'f TableFile {
        self.file
    }

    pub fn landed(self) -> Landed {
        Landed::new()
    }

    /// Set the header length to `logical`, which names bytes this sync covered.
    pub fn publish_len_at(&self, logical: u64) -> Result<(), StoreError> {
        self.file.set_logical_len(logical)
    }

    /// Write the length read before the sync into the header and sync it. An
    /// append that landed later stays past the header, so a later flush still
    /// cannot publish it unsynced.
    pub fn publish_len(self) -> Result<Synced<'f>, StoreError> {
        let (file, end) = (self.file, self.end);
        {
            let _hold = file.flush_lock.lock().unwrap_or_else(|e| e.into_inner());
            let cap = file.header_cap.load(Ordering::Acquire);
            if cap != 0 && end > cap {
                file.persist_hwm(end)?;
                let ram = file.published_len.load(Ordering::Acquire);
                file.header_cap
                    .store(if ram > end { end } else { 0 }, Ordering::Release);
            }
        }
        file.sync_data_only()
    }
}
