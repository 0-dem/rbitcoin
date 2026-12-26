Changed

- **The block queue's height and id indexes share one sliding window.** Two
  hand-written copies kept a dropped prefix and a rule for moving the tail.
  The window now sits on a `VecDeque`, which frees both ends as blocks leave.
  Its buffer keeps its largest size until the queue is empty.
