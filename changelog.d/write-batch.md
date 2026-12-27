Changed

- **Store writes that one sync has to cover now go through a batch that the
  sync consumes.** For appends, new scripthash files, scripthash slabs and
  undo images, and `txstat` overflow blobs, a batch write added below its sync
  no longer compiles. The syncs and their order are unchanged.
