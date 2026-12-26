Changed

- **The Lightning docs say that LDK over Electrum needs `--sh-index`.** They
  said no channel watch needs the index. LDK's Electrum sync looks up scripts
  and fails without it. (#2921)
