Security

- **Reject non-contiguous `headers` batches and prove milestone script-skip entries from checkpoints.** Non-contiguous header batches are now dropped before classification or storage. Milestone-path entries are recorded only when they link backward from a walk checkpoint or the milestone anchor, so unproven or pre-anchor short refills cannot bypass script verification during IBD or after restart/reseed.
