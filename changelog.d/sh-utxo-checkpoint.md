Changed

- A promoted scripthash history page keeps an empty UTXO checkpoint in its 88-byte header. The history list still starts after that header. Installing that page also creates an empty `scripthash.utxo` file before the history mark.
