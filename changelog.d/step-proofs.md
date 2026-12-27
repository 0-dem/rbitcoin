Changed

- **The scripthash and Class C commit steps now build their sync proofs from
  the syncs themselves.** Removing a head flush or a mark clear from one of
  these steps no longer compiles. The syncs and their order are unchanged.
