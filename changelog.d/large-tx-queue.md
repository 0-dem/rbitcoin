Fixed

- **A peer that answers with many large transactions is no longer
  disconnected.** Only 256 could wait behind a block. They now share the
  1,024-message limit with small ones. The byte limits are unchanged.
