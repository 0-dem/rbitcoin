Fixed

- **A compact-filter reply no longer mixes two chains.** A reorg while a
  `getcfilters`, `getcfheaders`, or `getcfcheckpt` was answered could send the
  new branch's filters under the old stop, or a filter under another block's
  hash. Each reply is now read from one state of the index, and a stop block
  that just left the chain is not answered (#1685).
