//! Exclusive datadir flock (Core `LockDirectories`).

use crate::config::NodeConfig;
use crate::error::NodeError;
#[cfg(unix)]
use rbitcoin_primitives::DisjointBits;
use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;

/// Held exclusive `.lock` files. Dropping releases the flock.
///
/// A duplicated fd shares the flock. Closing the original would leave the
/// datadir busy until that dup closed too. `LOCK_UN` releases it now.
#[derive(Debug)]
pub struct DirLocks {
    pub _files: Vec<File>,
}

impl Drop for DirLocks {
    fn drop(&mut self) {
        for file in &self._files {
            unlock(file);
        }
    }
}

/// Core-shaped lock refusal (operator name is rbitcoin; harness maps CLIENT_NAME).
pub fn lock_busy_msg(dir: &Path) -> String {
    format!(
        "Cannot obtain a lock on directory {}. rbitcoin is probably already running.",
        dir.display()
    )
}

/// Exclusive-lock the datadir and, when set, `--datadir-cold`.
pub fn lock_node_dirs(config: &NodeConfig) -> Result<DirLocks, NodeError> {
    let cold = config.datadir.cold.as_ref();
    if cold.is_some_and(|cold| same_dir(config.datadir.path(), cold)) {
        return Err(NodeError::Config(
            "datadir-cold must differ from datadir".into(),
        ));
    }
    let mut locks = DirLocks {
        _files: vec![lock_dir(config.datadir.path())?],
    };
    if let Some(cold) = cold {
        locks._files.push(lock_dir(cold)?);
    }
    Ok(locks)
}

/// One directory under two names, through a symlink or a relative path.
fn same_dir(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

#[doc(hidden)]
pub fn lock_dir(dir: &Path) -> Result<File, NodeError> {
    let path = dir.join(".lock");
    match open_lockfile(&path).and_then(|file| try_exclusive(&file).map(|()| file)) {
        Ok(file) => Ok(file),
        Err(e) if is_lock_busy_io(&e) => Err(NodeError::Locked(dir.to_path_buf())),
        Err(source) => Err(NodeError::Datadir {
            path: path.clone(),
            source,
        }),
    }
}

#[doc(hidden)]
pub fn is_lock_busy_io(e: &io::Error) -> bool {
    #[cfg(windows)]
    {
        // ERROR_SHARING_VIOLATION
        e.raw_os_error() == Some(32)
    }
    #[cfg(not(windows))]
    {
        e.kind() == io::ErrorKind::WouldBlock
    }
}

#[doc(hidden)]
pub fn open_lockfile(path: &Path) -> io::Result<File> {
    let mut opts = OpenOptions::new();
    no_follow(opts.create(true).read(true).write(true));
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        opts.share_mode(0);
    }
    opts.open(path)
}

/// A symlinked datadir file fails closed: the open neither reads nor creates
/// the link's target.
#[doc(hidden)]
pub fn no_follow(opts: &mut OpenOptions) -> &mut OpenOptions {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW);
    }
    opts
}

/// `LOCK_EX` in bit 1 and `LOCK_NB` in bit 2. Those bits do not overlap.
#[cfg(unix)]
#[doc(hidden)]
pub fn exclusive_nonblock_flags() -> i32 {
    debug_assert_eq!(libc::LOCK_EX, 2);
    debug_assert_eq!(libc::LOCK_NB, 4);
    DisjointBits::place_above(u64::from(libc::LOCK_EX as u32), 1, 2) as i32
}

#[doc(hidden)]
pub fn try_exclusive(file: &File) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        // EINTR is a caught signal, not another node. A short EAGAIN retry
        // covers a lock that was released in the same millisecond. A live
        // node still loses.
        let mut attempt = 0;
        loop {
            attempt += 1;
            // SAFETY: `file` is open. `LOCK_NB` returns instead of blocking.
            let rc = unsafe { libc::flock(file.as_raw_fd(), exclusive_nonblock_flags()) };
            if rc == 0 {
                return Ok(());
            }
            let err = io::Error::last_os_error();
            let interrupted = err.kind() == io::ErrorKind::Interrupted;
            if attempt == 8 || !(interrupted || is_lock_busy_io(&err)) {
                return Err(err);
            }
            if !interrupted {
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        }
    }
    #[cfg(windows)]
    {
        let _ = file;
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = file;
        Ok(())
    }
}

fn unlock(file: &File) {
    #[cfg(unix)]
    {
        use std::os::fd::AsRawFd;
        for _ in 0..64 {
            // SAFETY: `file` is open. `LOCK_UN` releases this description's flock.
            let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_UN) };
            if rc == 0 {
                break;
            }
            if io::Error::last_os_error().kind() != io::ErrorKind::Interrupted {
                break;
            }
        }
    }
    #[cfg(not(unix))]
    {
        let _ = file;
    }
}
