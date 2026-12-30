Fixed

- **Requesting missing compact-block transactions no longer waits on disk I/O or height-index rebuilds.** The node now reads the published height from an in-memory snapshot instead of catching up the height index (#3094).
