Fixed

- **Esplora names the chain tip on tip-dependent responses.** Routes whose answer depends on the tip name the tip their body was read at in `X-Bitcoin-Chain-Tip`, also when a block connects during the request, and answer 503 when that tip is reorged out before the reply.
- **`/tx/:txid/outspend(s)?asof=` rejects unconfirmed transactions.** It answers 404 for a transaction that is not confirmed at that block. It answered `spent: false`.
- **A transaction in a connecting block is no longer briefly missing.** It is no longer 404, or an empty outspends list, for a moment. The request waits, or gets a 503 to retry.
- **History responses fail cleanly when the script index changes.** `/internal/{address,scripthash}/:x/history` ends the body with an error, not a complete-looking list, when the script index is rebuilt or changed while the list is read.
- **A percent-encoded `?asof=` is read the same way everywhere.**
- **`POST /blindbit/v1/forward-tx` returns the txid even when the tip moves.** It answers with the txid also when the tip moves during the broadcast.
- **`inner_redeemscript_asm` shows `OP_PUSHDATA4` redeem scripts.** The redeem script of an input that pushes it with `OP_PUSHDATA4` is shown in `inner_redeemscript_asm`.
