Changed

- **Reopen after a crash has more tested cases and less code.** A filter
  index that stops inside a slot is cut to its last whole slot, and a schema
  22 `create.loc.ovf` whose rows are already 16 bytes gets only a new header.
  Checks that a crash could not reach are gone.
