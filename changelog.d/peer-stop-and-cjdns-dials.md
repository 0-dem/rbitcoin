Fixed

- **A peer disconnected during handshake stays disconnected.** It could come back as a new session with the same id (#2887).
- **CJDNS peers are found by `addnode remove`, address disconnect, and changed `--connect` hostname.** A CJDNS feeler no longer goes through `--proxy` (#2887).
- **A feeler gives up after the same connect timeout as other dials** (#2887).
- **An inbound connection waiting for an evicted peer's slot no longer holds up the ones behind it** (#2887).
