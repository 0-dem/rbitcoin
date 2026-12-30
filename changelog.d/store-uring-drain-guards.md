Security

- **A panic during an in-flight store read no longer frees page buffers before
  the reads finish.** The read path now drains in-flight reads before freeing
  page buffers on panic, avoiding a use-after-free. Early errors still drain
  explicitly.
