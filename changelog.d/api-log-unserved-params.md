Fixed

- **The API log leaves out the params of a method the node does not serve.** A
  wallet call sent to this node by mistake, such as `walletpassphrase` or
  `signrawtransactionwithkey`, wrote its passphrase or key to `--api-log` and
  to the TRACE log. Its line now shows `<redacted>`.
