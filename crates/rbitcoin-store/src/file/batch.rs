//! Writes that one data sync has to cover.

use super::{CrashMark, StoreError, Synced, TableFile};

/// Writes to one file that [`Self::sync`] makes durable.
///
/// The sync consumes the batch, so a write below it does not compile, and the
/// length it publishes is the end the batch reached:
///
/// ```
/// use rbitcoin_store::file::TableFile;
/// fn rows(f: &TableFile, at: u64) -> Result<(), rbitcoin_store::StoreError> {
///     let mut batch = f.batch();
///     batch.append(at, b"row")?;
///     batch.append(at + 3, b"late")?;
///     batch.sync()?.publish_len()
/// }
/// ```
///
/// ```compile_fail,E0382
/// use rbitcoin_store::file::TableFile;
/// fn rows(f: &TableFile, at: u64) -> Result<(), rbitcoin_store::StoreError> {
///     let mut batch = f.batch();
///     batch.append(at, b"row")?;
///     let synced = batch.sync()?;
///     batch.append(at + 3, b"late")?;
///     synced.publish_len()
/// }
/// ```
///
/// A caller can still write to the file without its batch. Such bytes are in
/// no batch, so no [`BatchSynced`] says anything about them.
#[must_use = "a batch is not durable until it is synced"]
pub struct WriteBatch<'f> {
    file: &'f TableFile,
    end: u64,
}

impl TableFile {
    /// Start a batch of writes to this file.
    pub fn batch(&self) -> WriteBatch<'_> {
        WriteBatch {
            file: self,
            end: self.logical_len(),
        }
    }
}

impl<'f> WriteBatch<'f> {
    pub fn file(&self) -> &'f TableFile {
        self.file
    }

    /// [`TableFile::write_uncommitted`]. Readers do not see the bytes until
    /// [`BatchSynced::publish_len`].
    pub fn append(&mut self, at: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.file.write_uncommitted(at, bytes)?;
        self.reach(at, bytes);
        Ok(())
    }

    /// No bytes reach no end: publishing `at` would name zeros past the
    /// capacity this batch syncs.
    fn reach(&mut self, at: u64, bytes: &[u8]) {
        if !bytes.is_empty() {
            self.end = self.end.max(at.saturating_add(bytes.len() as u64));
        }
    }

    /// Let the published length reach `end`, over zeros nothing wrote.
    pub fn reserve(&mut self, end: u64) -> Result<(), StoreError> {
        self.file.ensure_capacity(end)?;
        self.end = self.end.max(end);
        Ok(())
    }

    /// [`TableFile::overwrite`]. This and the writes below publish their own
    /// length.
    pub fn overwrite(
        &mut self,
        mark: &impl CrashMark,
        at: u64,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        self.file.overwrite(mark, at, bytes)?;
        self.reach(at, bytes);
        Ok(())
    }

    /// [`TableFile::append`].
    pub fn append_published(&mut self, at: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.file.append(at, bytes)?;
        self.reach(at, bytes);
        Ok(())
    }

    /// [`TableFile::write_unnamed`].
    pub fn write_unnamed(&mut self, at: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.file.write_unnamed(at, bytes)?;
        self.reach(at, bytes);
        Ok(())
    }

    /// [`TableFile::write_sector`].
    pub fn write_sector(&mut self, at: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.file.write_sector(at, bytes)?;
        self.reach(at, bytes);
        Ok(())
    }

    /// [`TableFile::write_replayed`].
    pub fn write_replayed(&mut self, at: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.file.write_replayed(at, bytes)?;
        self.reach(at, bytes);
        Ok(())
    }

    pub fn sync(self) -> Result<BatchSynced<'f>, StoreError> {
        Ok(BatchSynced {
            synced: self.file.sync_data_only()?,
            end: self.end,
        })
    }

    /// [`Self::sync`] on every batch, with the waits overlapped as in
    /// [`TableFile::sync_data_all`].
    pub fn sync_group(batches: Vec<Self>) -> Result<Vec<BatchSynced<'f>>, StoreError> {
        let files: Vec<&TableFile> = batches.iter().map(|b| b.file).collect();
        let synced = TableFile::sync_data_all(&files)?;
        Ok(batches
            .into_iter()
            .zip(synced)
            .map(|(batch, synced)| BatchSynced {
                synced,
                end: batch.end,
            })
            .collect())
    }
}

/// Every write of a [`WriteBatch`] is durable. Whatever names those bytes
/// takes this and not a [`Synced`], which any sync of the file returns.
#[derive(Debug)]
pub struct BatchSynced<'f> {
    synced: Synced<'f>,
    end: u64,
}

impl<'f> BatchSynced<'f> {
    pub fn file(&self) -> &'f TableFile {
        self.synced.file()
    }

    /// Set the header length to the end the batch reached.
    pub fn publish_len(&self) -> Result<(), StoreError> {
        self.file().set_logical_len(self.end)
    }
}
