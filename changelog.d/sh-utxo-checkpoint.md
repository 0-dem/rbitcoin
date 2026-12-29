Changed

- A promoted scripthash history page keeps an empty UTXO checkpoint in its 88-byte header. The history list still starts after that header. Installing that page also creates an empty `scripthash.utxo` file before the history mark. A pack that does not fit a body slab, including one past 65535 create fks, is one class 8..=24 slab in that file: a raw delta stream, `used = 2` in the pack word, and the count in `utxo_ckpt_len`. A rebuild deletes that file and the history mark together and clears the in-process mark bit.
