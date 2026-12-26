Fixed

- **A node whose disk fills stops instead of staying on an old tip.** A failed
  store write while connecting or disconnecting a block, or storing a header,
  left the node running and refusing every later block, even after space was
  freed. It now logs the failure and exits non-zero, as Core does (#2915).
