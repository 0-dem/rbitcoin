Fixed

- **REST `/rest/headers/` now accepts Core's `<hash>.<ext>[?count=<N>]` form
  (defaulting `count` to `5`) alongside deprecated `<count>/<hash>.<ext>`, and
  returns HTTP 200 with an empty reply for valid unknown or inactive block
  hashes** instead of HTTP 400 `Invalid hash` (#3053).
