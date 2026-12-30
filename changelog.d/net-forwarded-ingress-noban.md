Security

- **Evicting a forwarded-ingress peer no longer pauses loopback slots, and `noban` is exempt from inbound discouragement.** Peers arriving via `forwarded_ingress` (explicit `onion_bind` and forwarded IPv4 / IPv4-mapped loopback) no longer trigger a loopback slot pause when evicted, so evicted Tor peers cannot pause a `v1@127.0.0.1` wallet bind. IPv4-mapped loopback addresses are canonicalized. Hub-wide or matched `NOBAN` grants are exempt from inbound discouragement, preserving `apply_whitelist == false` on forwarded Tor listeners; manual bans are still checked separately.
