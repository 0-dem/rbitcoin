Fixed

- **Inbound peers saturating the global decode queue can no longer disconnect
  outbound, manual, `noban`, or light inbound peers.** The process-wide
  decode-queue byte cap now disconnects only unexempt inbound peers holding
  more than their protected share
  (`MIN_BLOCKING_POOL * DECODE_Q_MAX_BYTES / DEFAULT_MAX_INBOUND`); per-peer
  frame and byte caps still apply to every peer (#3090).
