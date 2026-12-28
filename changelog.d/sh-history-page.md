Added

- **Scripthash pages can store a history last page.** A `ver=3` megakey
  last page keeps the `ver=2` extent header and adds chain stats (transaction
  count, funded and spent output counts and sums). Its fk stream starts at
  byte 52. Connect and bulk pack still write `ver=2`. A forward append keeps
  a `ver=3` tail. An unlink or an out-of-order create that would repack that
  tail stops instead of discarding its stats. The store schema is unchanged,
  so a create-only index opens as before.
