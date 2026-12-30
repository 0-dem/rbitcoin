Security

- **`blockchain.tweaks.subscribe` bounds wave `txout.body` read spans.** With `--sp-tweaks`, wave reads are now partitioned into bounded spans (≤4 MiB, splitting on gaps >64 KiB) instead of one span across the entire wave, keeping sparse reads small and allowing waves whose eligible transactions span more than 64 MiB.
