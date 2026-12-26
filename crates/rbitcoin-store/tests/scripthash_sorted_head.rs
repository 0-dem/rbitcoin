use rbitcoin_primitives::Fk;
use rbitcoin_store::error::StoreError;
use rbitcoin_store::scripthash_layout::{pack8_bytes, ShHeadKey, ShHeadValue, SH_HEAD_VALUE_LEN};
use rbitcoin_store::scripthash_sorted_head::*;
use std::path::PathBuf;
use std::sync::atomic::Ordering;

fn tmp() -> PathBuf {
    let p = rbitcoin_store::testutil::fresh_path("shsort");
    let _ = std::fs::create_dir_all(&p);
    p.join("head")
}

fn key_of(i: u32) -> ShHeadKey {
    let mut k = [0u8; 16];
    k[0..4].copy_from_slice(&i.to_be_bytes());
    k
}

fn recs(n: u32) -> Vec<(ShHeadKey, [u8; SH_HEAD_VALUE_LEN])> {
    (0..n)
        .map(|i| {
            let v = ShHeadValue::inline_one(Fk(u64::from(i) + 1));
            (key_of(i), pack8_bytes(&v).unwrap())
        })
        .collect()
}

#[test]
fn sorted_head_open_reads_the_count() {
    let path = tmp();
    let recs = recs(3);
    SortedHead::write(&path, &recs).unwrap();
    let h = SortedHead::open(&path).unwrap();
    assert_eq!(h.count, 3);
    assert_eq!(
        h.get(&key_of(1)).unwrap().unwrap().inline_fks(),
        vec![Fk(2)]
    );

    let mut bad_ver = std::fs::read(&path).unwrap();
    bad_ver[4..6].copy_from_slice(&99u16.to_le_bytes());
    let verp = path.with_extension("count-ver");
    std::fs::write(&verp, &bad_ver).unwrap();
    std::fs::copy(idx_path(&path), idx_path(&verp)).unwrap();
    std::fs::copy(fuse_path(&path), fuse_path(&verp)).unwrap();
    let err = match SortedHead::open(&verp) {
        Ok(_) => panic!("open accepted a foreign version"),
        Err(err) => err,
    };
    assert!(
        matches!(err, StoreError::Corrupt(m) if m.contains("unsupported version")),
        "{err:?}"
    );

    // A cut file, or an index that does not name each page of it in turn.
    let data = std::fs::read(&path).unwrap();
    let idx = std::fs::read(idx_path(&path)).unwrap();
    let edited = |at: usize, with: &[u8]| {
        let mut idx = idx.clone();
        idx[at..at + with.len()].copy_from_slice(with);
        idx
    };
    let page_off = IDX_HEADER_LEN + 16;
    for (what, data, idx) in [
        ("cut in the header", &data[..12], idx.clone()),
        ("cut in the records", &data[..data.len() - 1], idx.clone()),
        ("index of another version", &data[..], edited(4, &[99, 0])),
        ("page before the records", &data[..], edited(page_off, &[8])),
        ("page between records", &data[..], edited(page_off, &[33])),
        ("no page", &data[..], edited(6, &[0])),
    ] {
        std::fs::write(&path, data).unwrap();
        std::fs::write(idx_path(&path), idx).unwrap();
        match SortedHead::open(&path) {
            Err(StoreError::Corrupt(m)) => {
                assert!(m.contains("scripthash sorted head"), "{what}: {m}")
            }
            Err(e) => panic!("{what}: {e}"),
            Ok(_) => panic!("{what}: opened"),
        }
    }
}

#[test]
fn sorted_head_locate_empty_count_or_empty_idx_is_none() {
    let dir = rbitcoin_store::testutil::TempDir::labeled("shsort-locate").unwrap();
    let path = dir.path.join("head");
    let recs = recs(3);
    let mut h = SortedHead::write(&path, &recs).unwrap();
    let key = key_of(1);
    assert!(h.locate_rec(&key).unwrap().is_some());
    h.count = 0;
    assert!(h.locate_rec(&key).unwrap().is_none());
    let mut h = SortedHead::write(&path, &recs).unwrap();
    h.idx.clear();
    assert!(h.locate_rec(&key).unwrap().is_none());
}

#[test]
fn sorted_head_hit_miss_update() {
    let path = tmp();
    let n = 10_000u32;
    let recs = recs(n);
    let h = SortedHead::write(&path, &recs).unwrap();
    assert_eq!(h.count, u64::from(n));
    assert!(h.fuse.is_some());
    assert_eq!(
        h.fuse.as_ref().unwrap().fingerprint_heap_bytes(),
        0,
        "sorted head fuse is mapped, not the build Box"
    );
    assert_eq!(h.path(), path.as_path());
    assert!(path.is_file());
    assert!(idx_path(&path).is_file());
    assert!(fuse_path(&path).is_file());

    h.preads.store(0, Ordering::Relaxed);
    let got = h.get(&key_of(1234)).unwrap().unwrap();
    assert_eq!(got.inline_fks(), vec![Fk(1235)]);
    assert!(
        h.preads.load(Ordering::Relaxed) <= 2,
        "hit must be ≤2 preads, got {}",
        h.preads.load(Ordering::Relaxed)
    );

    h.preads.store(0, Ordering::Relaxed);
    assert!(h.get(&key_of(n + 10_000)).unwrap().is_none());

    let new_val = ShHeadValue::slab(0, 2, 4096);
    assert!(h.update_value(&key_of(7), &new_val).unwrap());
    assert_eq!(h.get(&key_of(7)).unwrap().unwrap(), new_val);
    assert!(!h.update_value(&key_of(n + 1), &new_val).unwrap());

    let h2 = SortedHead::open(&path).unwrap();
    assert!(h2.fuse.is_some());
    assert_eq!(h2.get(&key_of(7)).unwrap().unwrap(), new_val);

    let unsorted = vec![(key_of(2), recs[0].1), (key_of(1), recs[0].1)];
    assert!(SortedHead::write(path.with_extension("bad"), &unsorted).is_err());
    let junk = path.with_extension("junk");
    std::fs::write(&junk, b"XXXX").unwrap();
    assert!(matches!(SortedHead::open(&junk), Err(StoreError::BadMagic)));
    let mut bad_ver = std::fs::read(&path).unwrap();
    bad_ver[4..6].copy_from_slice(&99u16.to_le_bytes());
    let verp = path.with_extension("ver");
    std::fs::write(&verp, &bad_ver).unwrap();
    std::fs::copy(idx_path(&path), idx_path(&verp)).unwrap();
    std::fs::copy(fuse_path(&path), fuse_path(&verp)).unwrap();
    assert!(SortedHead::open(&verp).is_err());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(idx_path(&path));
    let _ = std::fs::remove_file(fuse_path(&path));
    let _ = std::fs::remove_file(&junk);
    let _ = std::fs::remove_file(&verp);
    let _ = std::fs::remove_file(idx_path(&verp));
    let _ = std::fs::remove_file(fuse_path(&verp));
}

#[test]
fn sorted_ovf_fuse_skips_pread_on_miss() {
    let path = tmp();
    let n = 10_000u32;
    let recs = recs(n);
    let h = SortedHead::write(&path, &recs).unwrap();
    assert!(h.fuse.is_some());
    assert!(fuse_path(&path).is_file());

    h.preads.store(0, Ordering::Relaxed);
    assert!(h.get(&key_of(1234)).unwrap().is_some());
    assert!(h.preads.load(Ordering::Relaxed) <= 2);

    let mut saw_fuse_miss = false;
    for extra in 0..2000u32 {
        let k = key_of(n + 10_000 + extra);
        h.preads.store(0, Ordering::Relaxed);
        let got = h.get(&k).unwrap();
        if got.is_none() && h.preads.load(Ordering::Relaxed) == 0 {
            saw_fuse_miss = true;
            break;
        }
        assert!(got.is_none(), "absent key must not decode as present");
    }
    assert!(
        saw_fuse_miss,
        "ovf fuse must skip data/idx IO on a true miss"
    );

    assert!(SortedHead::open(&path).unwrap().fuse.is_some());
    let _ = std::fs::remove_file(fuse_path(&path));
    assert!(SortedHead::open(&path).is_err());

    let _ = std::fs::remove_file(&path);
    let _ = std::fs::remove_file(idx_path(&path));
}

#[test]
fn sorted_idx_roundtrip_and_short_file() {
    let path = tmp();
    let rows = vec![(key_of(1), 24u64), (key_of(2), 48)];
    write_idx(&path, &rows).unwrap();
    assert_eq!(read_idx(&path).unwrap(), rows);
    std::fs::write(&path, b"SHIX").unwrap();
    match read_idx(&path) {
        Err(StoreError::Corrupt("scripthash sorted head: bad idx")) => {}
        Err(err) => panic!("{err}"),
        Ok(_) => panic!("a short idx opened"),
    }
    let mut hdr = vec![0u8; IDX_HEADER_LEN + 8];
    hdr[0..4].copy_from_slice(IDX_MAGIC);
    hdr[4..6].copy_from_slice(&FORMAT_VER.to_le_bytes());
    hdr[6..10].copy_from_slice(&1u32.to_le_bytes());
    std::fs::write(&path, &hdr).unwrap();
    match read_idx(&path) {
        Err(StoreError::Corrupt("scripthash sorted head: short idx")) => {}
        Err(err) => panic!("{err}"),
        Ok(_) => panic!("a truncated idx entry opened"),
    }
}

/// Sorted idx samples one key per 170-rec page. `i < recs.len()` vs `<=` only
/// differs when `recs.len()` is a multiple of the page.
#[test]
fn sorted_head_write_idx_lands_on_page_boundary() {
    let dir = rbitcoin_store::testutil::TempDir::labeled("shsort-page").unwrap();
    let path = dir.path().join("head");
    let n = SH_SORTED_RECS_PER_PAGE as u32;
    let h = SortedHead::write(&path, &recs(n)).unwrap();
    assert_eq!(h.count, u64::from(n));
    assert_eq!(h.idx.len(), 1, "exactly one page of recs is one idx row");
    assert_eq!(
        h.get(&key_of(0)).unwrap().unwrap().inline_fks(),
        vec![Fk(1)]
    );
    assert_eq!(
        h.get(&key_of(n - 1)).unwrap().unwrap().inline_fks(),
        vec![Fk(u64::from(n))]
    );
    let h2 = SortedHead::write(dir.path().join("plus"), &recs(n + 1)).unwrap();
    assert_eq!(h2.idx.len(), 2, "one past a page opens a second idx row");
    drop(h2);
    drop(h);
}

#[test]
fn read_idx_exact_header_with_zero_rows() {
    let dir = rbitcoin_store::testutil::TempDir::labeled("shsort-idx0").unwrap();
    let path = dir.path().join("head");
    let mut hdr = vec![0u8; IDX_HEADER_LEN];
    hdr[0..4].copy_from_slice(IDX_MAGIC);
    hdr[4..6].copy_from_slice(&FORMAT_VER.to_le_bytes());
    hdr[6..10].copy_from_slice(&0u32.to_le_bytes());
    std::fs::write(&path, &hdr).unwrap();
    assert!(read_idx(&path).unwrap().is_empty());
}

#[test]
fn sorted_head_v3_keyed_and_legacy_v2_soft_open() {
    use rbitcoin_store::fuse8_filter::{SealedFuse8, MAGIC, VERSION_V3};
    use rbitcoin_store::scripthash_mphf::MIX_FOOTER_LEN;

    let dir = rbitcoin_store::testutil::TempDir::labeled("shsort-v3").unwrap();
    let p1 = dir.path.join("h1");
    let p2 = dir.path.join("h2");
    let data = recs(16);
    SortedHead::write(&p1, &data).unwrap();
    SortedHead::write(&p2, &data).unwrap();

    let f1 = std::fs::read(fuse_path(&p1)).unwrap();
    let f2 = std::fs::read(fuse_path(&p2)).unwrap();
    assert_eq!(&f1[0..4], MAGIC);
    assert_eq!(u32::from_le_bytes(f1[4..8].try_into().unwrap()), VERSION_V3);
    assert_eq!(
        &f1[f1.len() - MIX_FOOTER_LEN..f1.len() - MIX_FOOTER_LEN + 4],
        b"SHMX"
    );
    let body_len = u64::from_le_bytes(f1[8..16].try_into().unwrap());
    assert_eq!(16 + body_len as usize, f1.len());
    assert_ne!(
        &f1[f1.len() - 16..],
        &f2[f2.len() - 16..],
        "distinct writes must use distinct CSPRNG SipHash keys"
    );

    // v2-only reader (tx.head path) fails closed on BF8R v3, and Legacy key is rejected for v3 write.
    assert!(SealedFuse8::read_from(&fuse_path(&p1)).is_err());
    assert!(SealedFuse8::build(&[1, 2, 3])
        .unwrap()
        .write_keyed_to(
            &dir.path.join("legacy-key-rejected.fuse8"),
            rbitcoin_store::scripthash_mphf::MixKey::Legacy
        )
        .is_err());

    // Corrupt v3 SHMX magic/version/length reject on open.
    let mut bad = f1.clone();
    let tail = bad.len() - MIX_FOOTER_LEN;
    bad[tail] ^= 0xff;
    std::fs::write(fuse_path(&p1), &bad).unwrap();
    assert!(SortedHead::open(&p1).is_err());
    bad[tail] ^= 0xff;
    bad[tail + 4] ^= 0x02;
    std::fs::write(fuse_path(&p1), &bad).unwrap();
    assert!(SortedHead::open(&p1).is_err());
    bad[tail + 4] ^= 0x02;
    bad.truncate(bad.len() - 4);
    std::fs::write(fuse_path(&p1), &bad).unwrap();
    assert!(SortedHead::open(&p1).is_err());

    // Legacy BF8R v2 filter built with unkeyed mix_key16 soft-opens cleanly.
    let mut legacy_keys: Vec<u64> = data
        .iter()
        .map(|(k, _)| rbitcoin_store::scripthash_mphf::mix_key16(k))
        .collect();
    legacy_keys.sort_unstable();
    legacy_keys.dedup();
    SealedFuse8::build(&legacy_keys)
        .unwrap()
        .write_to(&fuse_path(&p1))
        .unwrap();
    let legacy = SortedHead::open(&p1).unwrap();
    assert_eq!(
        legacy.get(&key_of(5)).unwrap().unwrap().inline_fks(),
        vec![Fk(6)]
    );
    let updated = ShHeadValue::inline_one(Fk(999));
    assert!(legacy.update_value(&key_of(5), &updated).unwrap());
    assert_eq!(legacy.get(&key_of(5)).unwrap().unwrap(), updated);
}

#[test]
fn sorted_head_walk_crosses_chunk_and_page_boundaries() {
    // One full walk chunk, one full page, and a 1-record tail page.
    let n = (WALK_RECS + SH_SORTED_RECS_PER_PAGE + 1) as u32;
    let empty = pack8_bytes(&ShHeadValue::Empty).unwrap();
    let data: Vec<_> = recs(n)
        .into_iter()
        .enumerate()
        .map(|(i, (k, v))| (k, if i % 7 == 3 { empty } else { v }))
        .collect();
    let dir = crate::testutil::tmp("shsort");
    let path = dir.path.join("head");
    let h = SortedHead::write(&path, &data).unwrap();
    let mut seen = Vec::new();
    h.for_each_occupied(|k, v| {
        seen.push((k, v));
        Ok(())
    })
    .unwrap();
    let want: Vec<_> = (0..n)
        .filter(|i| i % 7 != 3)
        .map(|i| (key_of(i), ShHeadValue::inline_one(Fk(u64::from(i) + 1))))
        .collect();
    assert_eq!(seen.len(), want.len());
    assert!(
        seen == want,
        "walk must visit every non-empty record in key order"
    );
}

#[test]
fn sorted_head_walk_of_empty_file_visits_nothing() {
    let dir = crate::testutil::tmp("shsort");
    let path = dir.path.join("head");
    let h = SortedHead::write(&path, &[]).unwrap();
    h.for_each_occupied(|_, _| panic!("no records")).unwrap();
}

#[test]
fn sorted_head_write_leaves_no_tmp_and_errors_stop_the_walk() {
    let dir = crate::testutil::tmp("shsort");
    let path = dir.path.join("head");
    let h = SortedHead::write(&path, &recs(400)).unwrap();
    assert!(
        !rbitcoin_store::file::tmp_sidecar_path(&path).exists(),
        "data must be renamed into place, not left as a tmp"
    );
    let mut calls = 0u32;
    let err = h
        .for_each_occupied(|_, _| {
            calls += 1;
            if calls == 5 {
                return Err(StoreError::Corrupt("stop"));
            }
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(err, StoreError::Corrupt("stop")));
    assert_eq!(calls, 5);
}
