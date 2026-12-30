Fixed

- **A lookup wave no longer undoes a disconnect rewind of the started height.** The lookup mark was raised with a separate load and store, so a disconnect between them was overwritten, and a wave selected before the disconnect raised the mark again after it. The mark now carries the re-arm generation of its last rewind and advances in one step, and a wave selected before that rewind leaves it, so the node no longer keeps loc packs for heights above the disconnect.
