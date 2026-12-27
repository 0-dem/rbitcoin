use rbitcoin_primitives::TableKind;
use rbitcoin_store::file::{TableFile, WriteBatch, FILE_HEADER_LEN};
use rbitcoin_store::testutil::TempDir;

/// Rows staged in a batch stay past the end until the batch publishes, and
/// what it publishes is the end its own writes reached.
#[test]
fn a_batch_publishes_exactly_the_rows_it_wrote() {
    let dir = TempDir::labeled("write-batch").unwrap();
    let (pa, pb) = (dir.path().join("a"), dir.path().join("b"));
    let a = TableFile::create(&pa, TableKind::ArrayLink).unwrap();
    let b = TableFile::create(&pb, TableKind::ArrayLink).unwrap();
    let at = FILE_HEADER_LEN as u64;
    let header = |p| u64::from_le_bytes(std::fs::read(p).unwrap()[8..16].try_into().unwrap());

    let (mut rows, mut reserved) = (a.batch(), b.batch());
    // Written out of order: the end is the highest row, not the last write.
    rows.append(at + 8, &[2; 8]).unwrap();
    rows.append(at, &[1; 8]).unwrap();
    reserved.append(at, &[3; 4]).unwrap();
    reserved.reserve(at + 64).unwrap();
    let synced = WriteBatch::sync_group(vec![rows, reserved]).unwrap();
    assert_eq!((a.logical_len(), b.logical_len()), (at, at));
    assert_eq!((header(&pa), header(&pb)), (at, at));

    // A row that lands beside the batch is not in the length it publishes.
    a.write_uncommitted(at + 16, &[9; 8]).unwrap();
    for (batch, path) in synced.iter().zip([&pa, &pb]) {
        assert_eq!(batch.file().path(), path);
        batch.publish_len().unwrap();
    }
    a.flush().unwrap();
    b.flush().unwrap();
    drop(synced);
    drop((a, b));
    let a = TableFile::open(&pa, TableKind::ArrayLink).unwrap();
    let b = TableFile::open(&pb, TableKind::ArrayLink).unwrap();
    assert_eq!((a.logical_len(), b.logical_len()), (at + 16, at + 64));
    let (mut got, mut tail) = ([0u8; 16], [7u8; 64]);
    a.read_at(at, &mut got).unwrap();
    b.read_at(at, &mut tail).unwrap();
    assert_eq!(got, [[1u8; 8], [2; 8]].concat()[..]);
    assert_eq!((&tail[..4], &tail[4..]), (&[3u8; 4][..], &[0u8; 60][..]));
}

/// An empty row names nothing, however far out it is, and an in-place write
/// counts toward the end like a staged one.
#[test]
fn a_batch_end_is_the_end_of_its_bytes() {
    let dir = TempDir::labeled("write-batch-end").unwrap();
    let path = dir.path().join("a");
    let at = FILE_HEADER_LEN as u64;
    let file = TableFile::create(&path, TableKind::ArrayLink).unwrap();

    let mut empty = file.batch();
    empty.append(at + 4096, &[]).unwrap();
    empty.sync().unwrap().publish_len().unwrap();
    assert_eq!(file.logical_len(), at);

    let mut mixed = file.batch();
    mixed.write_unnamed(at, &[1; 16]).unwrap();
    mixed.append(at, &[2; 8]).unwrap();
    mixed.sync().unwrap().publish_len().unwrap();
    assert_eq!(file.logical_len(), at + 16);
    drop(file);
    let file = TableFile::open(&path, TableKind::ArrayLink).unwrap();
    let mut got = [0u8; 16];
    file.read_at(at, &mut got).unwrap();
    assert_eq!(got, [[2u8; 8], [1; 8]].concat()[..]);
}
