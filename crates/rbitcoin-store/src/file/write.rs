//! The ways to write a [`TableFile`], one function for each reason that a
//! crash in the middle of the write is safe.
//!
//! The plain in-place write and the plain length change are private to
//! `file`. An overwrite of durable bytes takes the mark that covers it:
//!
//! ```compile_fail,E0061
//! use rbitcoin_store::file::TableFile;
//! fn patch(f: &TableFile) -> Result<(), rbitcoin_store::StoreError> {
//!     f.overwrite(4096, &[0; 4096])
//! }
//! ```
//!
//! ```
//! use rbitcoin_store::file::{CrashMark, TableFile};
//! fn patch(f: &TableFile, mark: &impl CrashMark) -> Result<(), rbitcoin_store::StoreError> {
//!     f.overwrite(mark, 4096, &[0; 4096])
//! }
//! ```

use super::{StoreError, TableFile};

/// Proof that a crash mark is on disk: a page image under `store/guard/`, or
/// `scripthash.dirty`. It does not say which file or pages the mark covers.
/// `write_at` checks the pages of a file that has a live page mark, and the
/// write probe also finds a write to a file that has none. Arming the same
/// mark twice gives two tokens, and clearing with one leaves the other.
pub trait CrashMark: sealed::Sealed {}

mod sealed {
    pub trait Sealed {}
    impl Sealed for crate::page_guard::Armed {}
    impl Sealed for crate::scripthash_dirty::ShMarked<'_> {}
}

impl CrashMark for crate::page_guard::Armed {}
impl CrashMark for crate::scripthash_dirty::ShMarked<'_> {}

/// One disk sector. A write inside one lands whole or not at all
/// (crash-recovery.md, the sector rule).
const SECTOR: u64 = 512;

impl TableFile {
    /// Replace durable bytes under a crash mark.
    pub fn overwrite(
        &self,
        _mark: &impl CrashMark,
        offset: u64,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        self.write_at(offset, bytes)
    }

    /// Set the length under a crash mark.
    pub fn overwrite_len(&self, _mark: &impl CrashMark, logical: u64) -> Result<(), StoreError> {
        self.set_logical_len(logical)
    }

    /// Write bytes that nothing durable names yet: a new file, or room that a
    /// later synced record names.
    pub fn write_unnamed(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.write_at(offset, bytes)
    }

    /// Append past the durable end and publish the new length. A crash may
    /// keep the length and lose the bytes, so open must take its count from
    /// somewhere else, as Class A does from `class_a.synced`.
    pub fn append(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        debug_assert!(
            offset >= self.header_len_to_persist(),
            "append at {offset} is below the published end of {}",
            self.path.display()
        );
        self.write_at(offset, bytes)
    }

    /// Replace bytes inside one sector.
    pub fn write_sector(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        debug_assert!(
            bytes.is_empty() || offset / SECTOR == (offset + bytes.len() as u64 - 1) / SECTOR,
            "{} bytes at {offset} cross a sector",
            bytes.len()
        );
        self.write_at(offset, bytes)
    }

    /// Replace whole cells of `cell` bytes, each inside one sector. A crash
    /// leaves each cell old or new, so the reader must accept any mix.
    pub fn write_cells(&self, offset: u64, bytes: &[u8], cell: u64) -> Result<(), StoreError> {
        debug_assert!(
            SECTOR.is_multiple_of(cell)
                && offset.is_multiple_of(cell)
                && (bytes.len() as u64).is_multiple_of(cell),
            "{} bytes at {offset} are not whole {cell}-byte cells",
            bytes.len()
        );
        self.write_at(offset, bytes)
    }

    /// Replace bytes that open writes again from a synced copy: a fold
    /// image, an `.ahead` image, or an undo page.
    pub fn write_replayed(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.write_at(offset, bytes)
    }

    /// Replace bytes that every read checks and that can be computed again.
    pub fn write_checked(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        self.write_at(offset, bytes)
    }

    /// Publish a length over bytes that a later sync covers. Until then open
    /// must not trust the length.
    pub fn publish_len_unsynced(&self, logical: u64) -> Result<(), StoreError> {
        self.set_logical_len(logical)
    }

    /// Drop the rows past `logical`. The length is one sector, so a crash
    /// leaves the old end or the new one.
    pub fn cut_to(&self, logical: u64) -> Result<(), StoreError> {
        debug_assert!(
            logical <= self.logical_len(),
            "a cut to {logical} grows {}",
            self.path.display()
        );
        debug_assert!(
            !self.trailing_header,
            "the footer of {} may cross a sector",
            self.path.display()
        );
        self.set_logical_len(logical)
    }
}

/// The writes `file` keeps private, for a test that plants bytes or checks
/// the primitives.
#[cfg(feature = "testutil")]
pub trait RawWrites {
    fn write_at(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError>;
    fn write_at_pwrite(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError>;
    fn set_logical_len(&self, logical: u64) -> Result<(), StoreError>;
}

#[cfg(feature = "testutil")]
impl RawWrites for TableFile {
    fn write_at(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        TableFile::write_at(self, offset, bytes)
    }

    fn write_at_pwrite(&self, offset: u64, bytes: &[u8]) -> Result<(), StoreError> {
        TableFile::write_at_pwrite(self, offset, bytes)
    }

    fn set_logical_len(&self, logical: u64) -> Result<(), StoreError> {
        TableFile::set_logical_len(self, logical)
    }
}
