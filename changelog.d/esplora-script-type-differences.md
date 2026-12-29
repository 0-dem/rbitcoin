Changed

- **`COMPAT.md` names the scripts whose Esplora `scriptpubkey_type` differs
  from mempool/electrs.** rbitcoin follows Core for a bare multisig with 16 to
  20 keys, for the form of a multisig around bytes that are no keys, and for a
  script that starts with a disabled or reserved opcode.
