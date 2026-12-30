Fixed

- **A chain disconnect during a side-index build no longer panics or logs a wrapped height count.** The side-index builder now clears the build in progress on disconnect and computes the completed height count with saturating arithmetic (#3098).
