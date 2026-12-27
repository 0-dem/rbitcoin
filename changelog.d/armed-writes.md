Changed

- **Store code now has to show a crash mark to overwrite durable bytes.** The
  page marks and `scripthash.dirty` hand out a token, and the overwrite takes
  it. Every other in-place write calls a function named for the reason it is
  safe without one. No sync, write order or file format changed.
