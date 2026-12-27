#!/usr/bin/env bash
# Time-boxed workspace mutants. The ledger says what happened to each one
# last time. A job spends the first half of its budget on unfinished misses
# and new mutants, then takes the backlog, least recently tested first.
# MISSED is written for humans; it does not fail the run.
# Owner: TESTING.md (Mutation testing).
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
cd "$ROOT"

# One cargo-mutants output directory per batch, outside the artifact tree.
# Removed when the next batch starts, and again when this script exits.
cm_parent=""
cleanup_cm() {
  if [[ -n "$cm_parent" ]]; then
    rm -rf "$cm_parent"
    cm_parent=""
  fi
}
trap cleanup_cm EXIT

# 4 hours for this job. The nightly workflow runs two of these, 8 hours
# total. One crate suite is the unit of work, and two of them in parallel
# do not fit a hosted runner, so this is -j 1. The job timeout is 30
# minutes longer so the script can stop itself and the workflow can
# publish the state branch. GitHub-hosted jobs cannot run longer than 6 hours.
BUDGET_SEC="${MUTANTS_BUDGET_SEC:-14400}"
# One cargo-mutants process per source file. 27.1.0 emits `..` struct
# field deletes without applying --re, so a workspace-wide --re batch
# retests every such delete. --file keeps that repeat inside this file.
# The cap is how many queued names from that file one process may take.
BATCH="${MUTANTS_BATCH:-200}"
OUT="${MUTANTS_OUT:-mutants-nightly}"
LEDGER="${MUTANTS_LEDGER:-$OUT/ledger.tsv}"
QUEUE_PY="$ROOT/scripts/mutants_queue.py"
# One date for the whole job, so a run past midnight UTC is one night.
TODAY="$(date -u +%F)"

mkdir -p "$OUT"
echo "mutants-nightly: listing workspace mutants"
# Test harnesses, optional bench client, write probe, main trampolines, and
# logical && <-> || swaps are excluded (kept explicit here alongside
# .cargo/mutants.toml; both apply).
EXCLUDE_ARGS=(
  --exclude 'crates/rbitcoin-bench/**/*.rs'
  --exclude 'crates/rbitcoin-test/**/*.rs'
  --exclude '**/testutil.rs'
  --exclude '**/write_probe.rs'
  --exclude '**/src/main.rs'
  --exclude-re 'replace && with \|\|'
  --exclude-re 'replace \|\| with &&'
)
cargo mutants --features mutants --workspace "${EXCLUDE_ARGS[@]}" --list >"$OUT/listed.txt"
# --list includes code under a cfg this host does not compile. A mutant
# there changes nothing, so no test can fail.
rustc --print cfg >"$OUT/rustc.cfg"
python3 "$ROOT/scripts/mutants_cfg.py" --list "$OUT/listed.txt" --rustc-cfg "$OUT/rustc.cfg" \
  >"$OUT/all.txt"

# With no ledger, the last week's lines are new and the rest is backlog.
diff_args=()
if [[ ! -s "$LEDGER" ]]; then
  base="$(git rev-list -n 1 --before="7 days ago" HEAD)"
  git diff "${base:-HEAD}" HEAD --unified=0 -- crates >"$OUT/new.diff"
  diff_args=(--diff "$OUT/new.diff")
fi
read -r fresh_len backlog_len < <(python3 "$QUEUE_PY" queue \
  --list "$OUT/all.txt" --ledger "$LEDGER" --today "$TODAY" "${diff_args[@]}" \
  --out-fresh "$OUT/fresh.txt" --out-backlog "$OUT/backlog.txt" --out-keys "$OUT/keys.tsv")

echo "mutants-nightly: fresh=$fresh_len backlog=$backlog_len budget=${BUDGET_SEC}s"

: >"$OUT/missed.txt"
: >"$OUT/deps-catches.txt"
: >"$OUT/pread-catches.txt"
completed_total=0
batches=0
silent=0
fresh_off=0
backlog_off=0
start=$SECONDS
deadline=$((start + BUDGET_SEC))
# timeout(1) exits 124, or 137 when it had to send KILL.
hit_deadline() { (($1 == 124 || $1 == 137)); }

# One green workspace run per job. It does not warm the mutants scratch
# tree. Phase 2's timeout is five times the test half of this run.
# The full log stays in the artifact. The job log gets the failure names
# and a short tail.
show_baseline_failure() {
  local why=$1
  local ec=$2
  echo "mutants-nightly: workspace baseline ${why} (exit ${ec})"
  if [[ -f "$OUT/workspace-baseline.log" ]]; then
    grep -m 40 -E 'FAILED$|^error:|^error\[|panicked at' "$OUT/workspace-baseline.log" || true
    echo "mutants-nightly: workspace-baseline.log tail"
    tail -n 80 "$OUT/workspace-baseline.log" || true
  fi
}
echo "mutants-nightly: workspace baseline"
set +e
cargo test --no-run --features mutants --workspace --exclude rbitcoin-bench \
  >"$OUT/workspace-baseline.log" 2>&1
build_ec=$?
set -e
if ((build_ec != 0)); then
  show_baseline_failure "did not build" "$build_ec"
  exit "$build_ec"
fi
test_start=$SECONDS
set +e
cargo test --features mutants --workspace --exclude rbitcoin-bench \
  >>"$OUT/workspace-baseline.log" 2>&1
test_ec=$?
set -e
measured=$((SECONDS - test_start))
if ((test_ec != 0)); then
  show_baseline_failure "failed" "$test_ec"
  exit "$test_ec"
fi
if ((measured < 1)); then
  measured=1
fi
DEP_TIMEOUT="$(python3 "$QUEUE_PY" dependent-timeout --seconds "$measured")"
echo "mutants-nightly: workspace tests took ${measured}s; dependent timeout ${DEP_TIMEOUT}s"
cargo metadata --format-version 1 >"$OUT/metadata.json"

# Crate misses to run again, less the known ones whose dependents ran
# recently: $batch.misses, miss_re, remain, and their number in n_misses,
# which is 0 when no time is left for them. Not for an `if` condition: that
# would turn off `set -e` in here.
prepare_rerun() {
  python3 "$QUEUE_PY" due --ledger "$LEDGER" --keys "$OUT/keys.tsv" --today "$TODAY" \
    --slice "$slice" --phase1 "$log" "${pread_args[@]}" >"$batch.misses"
  n_misses="$(wc -l <"$batch.misses")"
  remain=$((deadline - SECONDS))
  if ((remain < 60)); then
    n_misses=0
  fi
  if ((n_misses == 0)); then
    return
  fi
  miss_re=(--file "$file")
  local line
  while IFS= read -r line; do
    miss_re+=(--re "$(python3 "$QUEUE_PY" re "$line")")
  done <"$batch.misses"
  # 27.1.0 still runs `..` struct-field deletes under --file. --iterate
  # skips names in caught.txt. Add every phase-1 name that is not in the
  # rerun list so those deletes and the carried misses are not run again.
  python3 "$QUEUE_PY" hide-unrequested --phase1 "$log" --rerun "$batch.misses" \
    --caught "$cm_parent/mutants.out/caught.txt"
  # So that a run that ends before its first result leaves no report.
  rm -f "$cm_parent/mutants.out/outcomes.json"
}

while ((SECONDS < deadline)); do
  remain=$((deadline - SECONDS))
  if ((remain < 60)); then
    break
  fi
  side="$(python3 "$QUEUE_PY" next-side \
    --elapsed "$((SECONDS - start))" --budget "$BUDGET_SEC" \
    --fresh-left "$((fresh_len - fresh_off))" --backlog-left "$((backlog_len - backlog_off))")"
  if [[ -z "$side" ]]; then
    break
  fi
  if [[ "$side" == "fresh" ]]; then
    offset=$fresh_off
  else
    offset=$backlog_off
  fi
  batch="$OUT/batch-$(printf %04d "$batches")-$side"
  batches=$((batches + 1))
  slice="$batch.names"
  python3 "$QUEUE_PY" file-batch \
    --queue "$OUT/$side.txt" --offset "$offset" --cap "$BATCH" >"$slice"
  requested="$(grep -c . "$slice")"
  file="$(head -n 1 "$slice" | cut -d: -f1)"
  cleanup_cm
  cm_parent="$(mktemp -d)"
  RE_ARGS=(--file "$file")
  while IFS= read -r line; do
    RE_ARGS+=(--re "$(python3 "$QUEUE_PY" re "$line")")
  done <"$slice"
  pkg="$(python3 "$QUEUE_PY" package-for --metadata "$OUT/metadata.json" --path "$file")"
  log="$batch.log"
  echo "mutants-nightly: batch side=$side at $offset ($requested mutants in $file, package $pkg, ${remain}s left)"
  # This crate only. cargo-mutants runs the unmutated suite once and times out at 5× that.
  set +e
  timeout --signal=TERM --kill-after=60s "$remain" \
    cargo mutants --features mutants --workspace "${EXCLUDE_ARGS[@]}" \
      --test-package "$pkg" --caught --unviable \
      --output "$cm_parent" \
      -j 1 \
      "${RE_ARGS[@]}" \
      >"$log" 2>&1
  ec=$?
  set -e

  record_args=()
  python3 "$QUEUE_PY" dependents --metadata "$OUT/metadata.json" --package "$pkg" >"$batch.deps"
  if [[ -s "$batch.deps" ]]; then
    record_args+=(--has-dependents)
  fi
  # The store has a second Linux backend, and every run above used io_uring.
  # Its misses get the store's suite again on libc pread, as `pread-release`
  # runs it in CI. No --baseline=skip: were the unmutated suite to fail there,
  # each miss would look caught. A miss with no result there stays unverified.
  pread_args=()
  n_misses=0
  if [[ "$pkg" == rbitcoin-store ]] && ! hit_deadline "$ec"; then
    prepare_rerun
  fi
  if ((n_misses > 0)); then
    echo "mutants-nightly: pread rerun for $pkg ($n_misses misses, ${remain}s left)"
    set +e
    timeout --signal=TERM --kill-after=60s "$remain" \
      env RBITCOIN_IO=pread cargo mutants --features mutants --workspace "${EXCLUDE_ARGS[@]}" \
        --test-package "$pkg" --caught --unviable \
        --output "$cm_parent" --iterate \
        -j 1 \
        "${miss_re[@]}" \
        >"$batch-pread.log" 2>&1
    ec=$?
    set -e
    pread_args=(--pread "$batch-pread.log")
    # The dependent run replaces this report, so read it before the batch is
    # recorded. It only explains a catch: without it, go on.
    python3 "$QUEUE_PY" catches --dir "$cm_parent/mutants.out" >>"$OUT/pread-catches.txt" ||
      echo "mutants-nightly: no pread catch report"
  fi
  deps_ec=0
  n_misses=0
  if ! hit_deadline "$ec" && [[ -s "$batch.deps" ]]; then
    prepare_rerun
  fi
  if ((n_misses > 0)); then
    dep_args=()
    while IFS= read -r dep; do
      dep_args+=(--test-package "$dep")
    done <"$batch.deps"
    echo "mutants-nightly: dependents for $pkg ($n_misses misses, ${remain}s left)"
    set +e
    timeout --signal=TERM --kill-after=60s "$remain" \
      cargo mutants --features mutants --workspace "${EXCLUDE_ARGS[@]}" \
        --baseline=skip --timeout "$DEP_TIMEOUT" --caught --unviable \
        --output "$cm_parent" --iterate \
        -j 1 "${dep_args[@]}" \
        "${miss_re[@]}" \
        >"$batch-deps.log" 2>&1
    deps_ec=$?
    set -e
    record_args+=(--phase2 "$batch-deps.log")
  fi
  if hit_deadline "$ec" || hit_deadline "$deps_ec"; then
    record_args+=(--cut)
  fi
  finished="$(python3 "$QUEUE_PY" record --ledger "$LEDGER" --keys "$OUT/keys.tsv" --today "$TODAY" \
    --slice "$slice" --phase1 "$log" "${pread_args[@]}" "${record_args[@]}" --missed "$OUT/missed.txt")"
  completed_total=$((completed_total + finished))
  if ((n_misses > 0)); then
    # The per-mutant logs go with cm_parent. Keep which test caught it.
    python3 "$QUEUE_PY" catches --dir "$cm_parent/mutants.out" >>"$OUT/deps-catches.txt"
  fi
  if hit_deadline "$ec" || hit_deadline "$deps_ec"; then
    echo "mutants-nightly: budget exhausted after $completed_total mutants"
    break
  fi
  if [[ "$side" == "fresh" ]]; then
    fresh_off=$((fresh_off + requested))
  else
    backlog_off=$((backlog_off + requested))
  fi
  # One file whose crate suite fails alone must not end the night. Five
  # batches in a row with no result is the runner, not the file.
  if ((finished > 0)); then
    silent=0
  else
    silent=$((silent + 1))
    echo "mutants-nightly: batch gave no result (exit $ec)"
    if ((silent >= 5)); then
      echo "mutants-nightly: $silent batches in a row gave no result; stopping"
      break
    fi
  fi
done

python3 "$QUEUE_PY" health --ledger "$LEDGER" --today "$TODAY" | tee "$OUT/health.txt"
echo "mutants-nightly: completed=$completed_total missed=$(grep -c . "$OUT/missed.txt" || true)"
if [[ -s "$OUT/missed.txt" ]]; then
  echo "mutants-nightly: MISSED (not a failure; extend a journey or delete the expression)"
  cat "$OUT/missed.txt"
fi
