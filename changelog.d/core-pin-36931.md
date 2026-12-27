Changed

- **Core's tests now run from Bitcoin Core master `f3136990`.** It is the
  merge of bitcoin/bitcoin#37039 and includes bitcoin/bitcoin#36853,
  bitcoin/bitcoin#36931, and bitcoin/bitcoin#37131. `script_tests.json`
  gains four rows where an empty or one-byte signature is found in the
  scriptCode, now 1,284. `feature_csv_activation.py` runs
  `OP_CHECKSEQUENCEVERIFY` again in its mixed time-type case (#2503).
  `tx_invalid.json` gains a negative output after a positive one, now 98
  rows. The `tx_invalid` harness runs `CheckTransaction` through the
  shipped block checks instead of its own copy, and both negative-output
  rows must reject as `bad-txns-vout-negative` (#2385).
  `p2p_invalid_messages.py` gains a CompactSize past `MAX_SIZE`. rbitcoin
  refuses that count as an oversize message and disconnects the peer, and
  the codec test now covers it. The script stays skip.
- **A JSON-RPC request with a non-string `method` or bad `params` now gets
  Core's reply.** A non-string method is `Method must be a string`, not
  `Missing method`. Params that are not an array or object are `-32600`
  `Params must be an array or object` (HTTP 400 for 1.x), not `-32602`
  with HTTP 500. The new pin's `interface_rpc.py` checks both.
