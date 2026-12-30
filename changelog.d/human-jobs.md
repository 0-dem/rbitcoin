Changed

- **The job pages read as short sentences.** The crash-recovery operator
  section leads with reindex, rebuild, refuse, or leave Class A. Long
  RPC notes, the release playbook, the contributing principles, and the
  test catalog keep the same commands, numbers, and error codes. `docs/crash-recovery.md` now spells out those existing reopen rules
  (removing obsolete `tx.head.new`/`tx.head.resize` files, rebuilding two
  unsealed non-tail segments from Class A when bodies exist, and deleting
  the sibling file on a flat `tx.head.meta` refusal).
