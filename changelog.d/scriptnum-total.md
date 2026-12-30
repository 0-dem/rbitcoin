Fixed

- **Script numbers encode the whole 64-bit range.** Encoding the lowest 64-bit
  value panicked. It now returns the nine bytes Bitcoin Core's
  `CScriptNum::serialize` returns. No script reaches that value: arithmetic
  operands are at most four bytes.
- **Script number decoding has two widths.** Decoding an arithmetic operand
  reads at most four bytes, and decoding a CLTV or CSV operand reads at most
  five. The free width argument is gone: with a width above eight, an operand
  of nine bytes or more panicked.
