Changed

- **A history scripthash is read from its list.** Chain stats and balance
  at the indexed tip come from the `ver=3` last-page header, with no create
  join and no `--max-sh-creates` cap. An older pin recomputes those totals
  from the confirmed rows and stops at the cap. A limited history page
  walks that list and loads value only for the rows it returns. An unpaged
  history dump and listunspent still stop at the cap. A create-only key
  still joins and still stops at the cap. The store schema is unchanged.
