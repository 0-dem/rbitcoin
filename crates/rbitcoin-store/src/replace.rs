//! Every file rename goes through this module.
//! `lint/ast-grep/rules/rename-direct.yml` refuses a direct `fs::rename`.
//!
//! Replacing a file safely takes four steps: write a temp file, sync it,
//! rename it, sync the directory. The types keep the order, and a caller that
//! leaves a step out says so by the function it calls:
//!
//! ```
//! use rbitcoin_store::replace::Staged;
//! # let dir = rbitcoin_store::testutil::TempDir::labeled("replace-doc").unwrap();
//! # let (tmp, path) = (dir.path().join("a.tmp"), dir.path().join("a"));
//! Staged::write(&tmp, b"bytes")?.sync()?.rename(&path)?.sync_dir()?;
//! # Ok::<(), std::io::Error>(())
//! ```
//!
//! A temp file that was not synced has no `rename`:
//!
//! ```compile_fail
//! use rbitcoin_store::replace::Staged;
//! fn unsynced(tmp: &std::path::Path, path: &std::path::Path) -> std::io::Result<()> {
//!     Staged::write(tmp, b"bytes")?.rename(path)?.sync_dir()
//! }
//! ```

use crate::durability::Durable as _;
use crate::file::fsync_parent_dir;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

/// A temp file whose bytes may not be durable yet.
#[derive(Debug)]
pub struct Staged {
    file: File,
    tmp: PathBuf,
}

impl Staged {
    /// Create `tmp`, or truncate the one an earlier try left.
    pub fn create(tmp: &Path) -> io::Result<Self> {
        Ok(Self::from_file(File::create(tmp)?, tmp))
    }

    /// [`Self::create`], then write `bytes`.
    pub fn write(tmp: &Path, bytes: &[u8]) -> io::Result<Self> {
        let mut staged = Self::create(tmp)?;
        staged.write_all(bytes)?;
        Ok(staged)
    }

    /// `file` is `tmp`, opened by a caller that needs its own flags or mode.
    pub fn from_file(file: File, tmp: &Path) -> Self {
        Self {
            file,
            tmp: tmp.to_path_buf(),
        }
    }

    pub fn file_mut(&mut self) -> &mut File {
        &mut self.file
    }

    /// Sync the bytes and close the file.
    pub fn sync(self) -> io::Result<StagedSynced> {
        self.file.durable_sync_all()?;
        Ok(StagedSynced { tmp: self.tmp })
    }

    /// Rename without any sync. A power cut may leave `to` old, missing,
    /// empty or cut short, so this is only for a file its reader checks or
    /// can do without.
    pub fn rename_unsynced(self, to: &Path) -> io::Result<()> {
        drop(self.file);
        std::fs::rename(&self.tmp, to)
    }
}

impl Write for Staged {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.file.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.file.flush()
    }
}

/// A temp file whose bytes are durable. It is closed: Windows does not rename
/// every open file.
#[derive(Debug)]
pub struct StagedSynced {
    tmp: PathBuf,
}

impl StagedSynced {
    /// `tmp` is a table file [`crate::file::TableFile::into_staged`] synced
    /// and closed.
    pub(crate) fn of_table(tmp: &Path) -> Self {
        Self {
            tmp: tmp.to_path_buf(),
        }
    }

    pub fn rename(self, to: &Path) -> io::Result<Renamed> {
        move_file(&self.tmp, to)
    }

    /// [`Self::rename`], but where Windows refuses to replace `to`, remove
    /// `to` and rename again. Elsewhere a failed rename leaves `to` in place.
    pub fn rename_or_remove_first(self, to: &Path) -> io::Result<Renamed> {
        move_file(&self.tmp, to).or_else(|e| {
            let refused = matches!(
                e.kind(),
                io::ErrorKind::AlreadyExists | io::ErrorKind::PermissionDenied
            );
            if !cfg!(windows) || !refused || !self.tmp.exists() || !to.exists() {
                return Err(e);
            }
            std::fs::remove_file(to)?;
            move_file(&self.tmp, to)
        })
    }
}

/// The new name is in place. Until its directory is synced, a power cut may
/// leave the old file there, or no file when there was none.
#[must_use = "sync the directory, or say that the rename may be lost"]
#[derive(Debug)]
pub struct Renamed {
    to: PathBuf,
}

impl Renamed {
    /// Sync the directory that holds the new name. After a move out of
    /// another directory, that one is not synced. Windows has no directory
    /// sync, so there this does nothing.
    pub fn sync_dir(self) -> io::Result<()> {
        fsync_parent_dir(dir_of(&self.to))
    }

    /// Leave the directory unsynced: a power cut may undo the rename.
    pub fn dir_unsynced(self) {}
}

/// The directory that holds `path`. A bare filename is in the working
/// directory.
pub(crate) fn dir_of(path: &Path) -> &Path {
    match path.parent() {
        Some(dir) if !dir.as_os_str().is_empty() => dir,
        _ => Path::new("."),
    }
}

/// Give an existing file a new name. This does not sync its bytes.
pub fn move_file(from: &Path, to: &Path) -> io::Result<Renamed> {
    std::fs::rename(from, to)?;
    Ok(Renamed {
        to: to.to_path_buf(),
    })
}
