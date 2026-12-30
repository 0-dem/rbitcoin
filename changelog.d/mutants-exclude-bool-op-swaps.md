Changed

- **Nightly `cargo-mutants` excludes `&&`/`||` swaps and re-enables collapsible-if clippy lints.** Excluded `replace && with ||` and `replace || with &&` in `.cargo/mutants.toml` and `scripts/mutants-nightly.sh`, re-enabled `clippy::collapsible_if` and `clippy::if_same_then_else`, rejoined split `if` blocks across the workspace, and removed tests and `#[doc(hidden)]` helper exports obviated by the exclusion.
