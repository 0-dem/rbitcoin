Fixed

- **A reorg syncs the address index less often.** Taking a block back synced the
  index separately for every address with a long history in that block, while
  address reads waited. Addresses that only lose rows of their newest page now
  share one sync per index file. One that loses a whole page, or needs another,
  is still synced on its own.
