Fixed

- **An Electrum `blockchain.outpoint.subscribe` that returns an error no longer
  subscribes.** The outpoint was added before its status was read, so a failed
  read left a subscription that sent notifications and held a slot under the
  cap. One the client already holds stays (#2878).
