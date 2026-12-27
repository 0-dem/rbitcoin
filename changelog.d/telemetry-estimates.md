Changed

- **Performance counters and buffer estimates have one owner each.** Only
  `confirm_stats::add` checks for zero; a dozen callers repeated it. One
  function bounds a `txout` row, and the three pin kinds use it. Counter
  values and stored bytes are unchanged.
