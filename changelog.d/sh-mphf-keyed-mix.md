Security

- **Two chosen scripts can no longer break a new address index.** The index's
  sealed files found a script by a 64-bit value that anyone can compute, so
  two scripts with the same value could be made on purpose. Paying both made
  every later build of the index fail, and on a node with a finished index,
  payments to them could go missing from address lookups. Keyed SipHash-2-4
  now protects sealed `.mphf` files, `ScriptHashHead` ingest open-addressing
  (`SHMX` footer), `SortedHead` L0 and Pass-1 `.fuse8` filters (`BF8R` v3
  envelope), and in-memory materialize maps, with no `SCHEMA_VERSION` bump.
  Chain validation was never affected.
  Files from 0.10.x still open, but keep the old scheme until the index is
  rebuilt, and log a warning at each start. An attack takes deliberate work
  and none is known. To move to the new files, start once with `--sh-index`
  and `RBITCOIN_SH_FORCE_REBUILD=1`, which takes hours on mainnet. The same
  rebuild repairs an index that lost payments this way. 0.10.x cannot open
  the new files (`sh mphf: tag length`, `scripthash head slots not power of
  two`, or `tx.head fuse version`): on 0.10.3–0.10.5 rebuild with
  `RBITCOIN_SH_FORCE_REBUILD=1`, or on 0.10.0–0.10.2 remove
  `store/scripthash*`. Before going back, read
  [Address index files from 0.10.x](docs/operator/storage.md#address-index-files-from-010x).
