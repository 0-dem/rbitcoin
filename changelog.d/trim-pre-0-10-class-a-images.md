Changed

- **Pre-0.10 Class A page images are refused, not replayed.** No release
  wrote `tear_guard/` or `{stem}.kept`; only a pre-0.10 master build did.
  Open now stops with `Corrupt` and leaves the files on disk. Open the
  datadir once with 0.10 to replay and remove them.
- **A schema-29 `spend.pages` log is refused, not dropped.** No release
  wrote one, but a development build did, and its images may hold spends
  the dense `spent.body` does not. Open adopts the body and refuses a
  committed `spend.pages` log; open that datadir once with 0.10 to adopt
  it. Uncommitted images name no spends and are removed unread.
