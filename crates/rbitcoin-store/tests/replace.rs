use rbitcoin_store::replace::{move_file, Staged};
use rbitcoin_store::testutil::TempDir;
use std::io::Write as _;

/// A save over an older file, then the three ways to finish it.
#[test]
fn a_replaced_file_holds_the_new_bytes_and_syncs_only_what_was_asked() {
    let dir = TempDir::labeled("replace").unwrap();
    let (tmp, path) = (dir.path().join("a.tmp"), dir.path().join("a"));
    let read = || std::fs::read(&path).unwrap();
    // A longer temp file an interrupted save left behind is cut, not kept.
    std::fs::write(&tmp, b"left by a crash").unwrap();

    let mut staged = Staged::create(&tmp).unwrap();
    staged.write_all(b"one").unwrap();
    let renamed = staged.sync().unwrap().rename(&path).unwrap();
    #[cfg(debug_assertions)]
    rbitcoin_store::file::arm_fsync_dir_trace();
    renamed.sync_dir().unwrap();
    #[cfg(all(unix, debug_assertions))]
    assert_eq!(rbitcoin_store::file::take_fsynced_dirs(), [dir.path()]);
    assert_eq!(read(), b"one");
    assert!(!tmp.exists());

    #[cfg(debug_assertions)]
    rbitcoin_store::file::arm_fsync_dir_trace();
    let synced = Staged::write(&tmp, b"two").unwrap().sync().unwrap();
    assert_eq!(read(), b"one", "the old file stays until the rename");
    synced.rename(&path).unwrap().dir_unsynced();
    assert_eq!(read(), b"two");
    Staged::write(&tmp, b"three")
        .unwrap()
        .rename_unsynced(&path)
        .unwrap();
    assert_eq!(read(), b"three");
    let moved = dir.path().join("b");
    move_file(&path, &moved).unwrap().dir_unsynced();
    assert_eq!(std::fs::read(&moved).unwrap(), b"three");
    #[cfg(debug_assertions)]
    assert!(rbitcoin_store::file::take_fsynced_dirs().is_empty());
}

/// A platform that refuses to replace the old name gets it removed first.
#[test]
fn rename_or_remove_first_clears_a_name_the_platform_will_not_replace() {
    let dir = TempDir::labeled("replace-refused").unwrap();
    let (tmp, path) = (dir.path().join("a.tmp"), dir.path().join("a"));
    let staged = || Staged::write(&tmp, b"new").unwrap().sync().unwrap();
    std::fs::write(&path, b"old").unwrap();
    staged()
        .rename_or_remove_first(&path)
        .unwrap()
        .dir_unsynced();
    assert_eq!(std::fs::read(&path).unwrap(), b"new");

    // A rename that fails for any other reason leaves the live file alone.
    let gone = staged();
    std::fs::remove_file(&tmp).unwrap();
    assert!(gone.rename_or_remove_first(&path).is_err());
    assert_eq!(std::fs::read(&path).unwrap(), b"new");

    // Neither the rename nor the remove can clear a directory in the way.
    let blocked = dir.path().join("d");
    std::fs::create_dir(&blocked).unwrap();
    assert!(staged().rename_or_remove_first(&blocked).is_err());
    assert_eq!(
        std::fs::read(&tmp).unwrap(),
        b"new",
        "the new bytes survive"
    );
}
