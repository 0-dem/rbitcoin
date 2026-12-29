Fixed

- **IBD no longer stalls when a fork switch or dead-end rewind happens at or
  above the confirmed tip.** `drop_queue_above` now clamps `max_ordered_height`
  (to the retained queued height), `max_ready_height`, `densify_scan_lo`, and
  `densify_ready_through`, covering `drop_dead_path`, `rewind_to`,
  `promote_challenger`, `adopt_heavier`, and `replace_unproved_queue` (#3091).
