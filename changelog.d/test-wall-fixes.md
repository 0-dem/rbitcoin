Fixed

- **Wrong-type or unknown `waitfor*` parameters and request envelopes
  fail before arming the HTTP wait.** The HTTP server now validates the
  JSON-RPC envelope and parses `waitforblock`, `waitforblockheight`, and
  `waitfornewblock` with the same parser as dispatch before it waits. An
  unknown named parameter on `waitfornewblock` previously slept the
  default 30-second timeout before dispatch rejected it.
