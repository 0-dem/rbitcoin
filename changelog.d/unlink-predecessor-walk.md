Fixed

- **Unlinking from the tail of a large scripthash extent no longer rereads
  the whole extent, and no longer fails above 100,000 pages.** Finding the
  page before a linked tail page walked from the extent's first page, one
  4 KiB read per page, for every dropped tail page, and gave up with
  `Corrupt` past 100,000 pages. It now starts at the extent's last page,
  falls back to the first page only when the stored page count is inflated,
  and allows the same 1,000,000-page chain as reads (#2889).
