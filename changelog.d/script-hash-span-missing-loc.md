Fixed

- **A scripthash scan refuses a create without a `create.loc` row.** The scan
  that fills the scripthash index ended early and reported success when a create
  in its range had no location row, and the range was then recorded as indexed.
  It is now a `Corrupt` error.
