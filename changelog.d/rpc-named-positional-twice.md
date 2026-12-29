Fixed

- **A parameter given both in `args` and by name is refused.** A mixed call
  such as `getblockhash {"args": [0], "height": 0}` used the named value and
  ignored the positional one. Every method now answers Core's `-8`
  `Parameter height specified twice both as positional and named argument`,
  as only `echo` did before.
