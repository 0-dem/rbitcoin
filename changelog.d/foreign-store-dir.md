Fixed

- **A first start no longer deletes files it did not create.** A `{datadir}/store` with no store in it was taken for a first start that was cut short, and everything in it was removed. The node now refuses to start and names the first file, unless the files are its own cut-short creation. A `lost+found` directory does not count as a foreign file, including in a new `--datadir-cold`.
