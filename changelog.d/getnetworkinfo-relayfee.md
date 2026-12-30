Fixed

- **`getnetworkinfo.relayfee` now reflects `--min-relay-tx-fee`, matching
  `getmempoolinfo.minrelaytxfee`.** `incrementalfee` stays at the fixed
  incremental relay fee (#3038).
