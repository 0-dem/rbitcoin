Fixed

- **A reorg can drop a block filter or tweak segment on every Windows
  filesystem.** The segment's files were still open when they were removed,
  which exFAT, FAT32 and some SMB volumes refuse. They are closed first, as
  before 0.11 (#3122).
