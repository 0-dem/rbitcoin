Added

- `RBITCOIN_SH_INDEX_SPENDS=1` promotes scripthash keys at the extent floor to a history list. The first history page advances store meta to 32, which an older binary refuses. Later blocks keep that list and its totals current. Without the flag the index stays create-only and meta stays 31.
