Changed

- **`COMPAT.md` names the scripts whose Esplora `scriptpubkey_type` differs
  from mempool/electrs.** These are a bare multisig with 16 to 20 keys, a
  script that only starts and ends like a multisig, and a script that starts
  with a disabled or reserved opcode.
