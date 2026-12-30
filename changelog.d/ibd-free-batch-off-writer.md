Changed

- **IBD frees a written batch on its own thread.** The confirm write used to free each batch's decoded blocks and parent maps before taking the next one. It now hands the batch to a separate drop thread. One batch waits there behind the one being freed, and the write blocks handing over a third. `ibd: perf_full` reports that wait as `write.free_wait_ms`.
