Fixed

- **On a full slot table, a CPFP child or package member no longer evicts its
  own parent before insertion.** `finish_commit_inner` now always calls
  `make_room_protecting` instead of plain `make_room`, syncing evicted deaths
  when `sync_deaths` is set (#3096).
