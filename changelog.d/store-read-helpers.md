Changed

- **Store reads share one completion check and one way to walk rows in
  chunks.** About a dozen places wrote out the same errno and short-read test,
  and eight the same chunk arithmetic. What a caller sees is unchanged, except
  the text of three short-read errors, which now all say `short read`.
