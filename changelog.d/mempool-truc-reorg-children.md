Fixed

- **A version-3 parent no longer keeps a second child when a new child
  replaces only one of them.** A reorg can put a TRUC parent back above two
  children. A child that conflicted with just one of the two was admitted, so
  the pool still held a parent with two. It is now `TRUC-violation` unless it
  replaces all of them (#3125).
