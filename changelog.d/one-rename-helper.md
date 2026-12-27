Changed

- **Every file rename in the node now goes through one helper.** A temp file
  has to be synced before it can replace another file, and code that skips a
  sync says so. Which files are synced is unchanged, and a lint refuses a
  direct `fs::rename`.
