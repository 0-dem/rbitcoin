Fixed

- **Disconnecting peers now free their slot and queued bytes without waiting
  on discarded non-block decodes.** Pending non-block decode tasks are aborted
  immediately on disconnect or queue drop, while block bodies (`block`,
  `cmpctblock`, `blocktxn`) still apply in order and already-finished non-block
  decode errors (such as oversized messages) still score (#3093).
