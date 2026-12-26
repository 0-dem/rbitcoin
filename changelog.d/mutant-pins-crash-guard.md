Changed

- **Tests now fail when the crash guard saves the wrong pages.** A write to
  the confirmed table that stops at its sync is torn in every page it wrote,
  then restored and compared byte for byte with a table that never crashed.
  The RPC tests also cover amounts at Core's 18-digit limit, `setban` for an
  address inside a banned range, and the counter in `longpollid`. The code
  under test does not change.
