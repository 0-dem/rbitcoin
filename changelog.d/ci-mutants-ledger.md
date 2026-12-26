Changed

- **The nightly mutants job remembers every mutant.** `ledger.tsv` on
  `mutants-state` replaces the cursor. Its position in the new-code queue
  skipped any mutant added behind it, which was most of a week's changes.
  Unfinished misses now run first, then mutants never tested, then the least
  recently tested, and both jobs give new code half their budget.
- **`missed.txt` lists confirmed misses only.** A miss whose dependents did
  not finish waits for the next job instead. A known miss reruns its
  dependents every 60 days, not on every pass. Mutants in code the Linux job
  does not compile are no longer run.
