Fixed

- **A data directory on a filesystem that cannot lock reports that error.** It
  said rbitcoin was probably already running.
- **`--datadir-cold` that is a symlink to the datadir** says the two must
  differ, for the same reason.
