Changed

- **Three short-read errors now all say `short read`.** Store reads now share one
  completion check (about a dozen places) and one way to walk rows in chunks
  (eight places). What a caller sees is otherwise unchanged.
