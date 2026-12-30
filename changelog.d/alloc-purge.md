Fixed

- **Freed allocator pages are returned to the OS while the node is idle.** mimalloc purges only when a thread allocates, so after a download burst those pages stayed committed and the kernel swapped them. The node now asks mimalloc to release them (`mi_collect(true)`) every 30 seconds from startup until shutdown.
