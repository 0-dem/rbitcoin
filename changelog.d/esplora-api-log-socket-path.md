Fixed
- **An Esplora test of the API log runs with the default macOS `TMPDIR`.**
  `esplora_api_log_records_peer_and_caps_long_path` put its unix socket below
  a labeled temp directory. With that `TMPDIR` the path is longer than macOS
  allows, and the test failed.
