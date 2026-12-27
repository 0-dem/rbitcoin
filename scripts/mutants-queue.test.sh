#!/usr/bin/env bash
# Ledger and queue for the nightly mutants job. Does not run cargo-mutants.
set -euo pipefail

ROOT="$(cd "$(dirname "$0")/.." && pwd)"
PY="$ROOT/scripts/mutants_queue.py"
CFG="$ROOT/scripts/mutants_cfg.py"
PASS=0
FAIL=0
source "$ROOT/scripts/contract-assert.sh"


tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The ledger keys a mutant by path, operator text, source line, and which
# repeat of that line it is. A small tree stands in for the workspace.
src="$tmp/tree/crates/a/src"
mkdir -p "$src"
printf '%s\n' 'fn one() { a + b }' 'fn two() { a + b }' 'x == y' 'x == y' >"$src/early.rs"
printf '%s\n' 'late < 1' 'late < 2' >"$src/late.rs"
E=crates/a/src/early.rs
L=crates/a/src/late.rs
e1="$E:1:14: replace + with - in one"
e2="$E:2:14: replace + with - in two"
d1="$E:3:3: replace == with != in f"
d2="$E:4:3: replace == with != in f"
l1="$L:1:6: replace < with > in g"
l2="$L:2:6: replace < with > in g"
queue() { # list ledger today [diff]
  python3 "$PY" queue --list "$1" --ledger "$2" --root "$tmp/tree" --today "$3" \
    ${4:+--diff "$4"} \
    --out-fresh "$tmp/fresh.txt" --out-backlog "$tmp/backlog.txt" --out-keys "$tmp/keys.tsv"
}
record() { # today slice phase1 [phase2 [args...]]
  local today=$1 slice=$2 p1=$3 p2=${4:-}
  shift 3; if (($#)); then shift; fi
  python3 "$PY" record --ledger "$tmp/l.tsv" --keys "$tmp/keys.tsv" --today "$today" \
    --slice "$slice" --phase1 "$p1" ${p2:+--phase2 "$p2"} --missed "$tmp/m.txt" "$@"
}
row() { # name column (2 status, 3 first_seen, 4 last_run, 5 deps_at, 6 tries)
  local key
  key="$(awk -F'\t' -v n="$1" '$1 == n {print $2}' "$tmp/keys.tsv")"
  awk -F'\t' -v k="$key" -v c="$2" '$1 == k {print $c}' "$tmp/l.tsv"
}

printf '%s\n' "$e1" "$e2" "$d1" "$d2" "$l1" "$l2" 'not a mutant' >"$tmp/list.txt"
cat >"$tmp/diff.txt" <<EOF
diff --git a/$L b/$L
--- a/$L
+++ b/$L
@@ -1,0 +2 @@
+late < 2
EOF
: >"$tmp/l.tsv"
counts="$(queue "$tmp/list.txt" "$tmp/l.tsv" 2026-01-01 "$tmp/diff.txt")"
assert_ok "an empty ledger queues only recently changed lines as new" \
  test "$counts $(cat "$tmp/fresh.txt")" = "1 5 $l2"
assert_ok "an empty ledger puts every other mutant in the backlog, in list order" \
  test "$(cat "$tmp/backlog.txt")" = "$(printf '%s\n' "$e1" "$e2" "$d1" "$d2" "$l1")"

# Two identical lines are two mutants.
assert_ok "identical lines have distinct keys" \
  test "$(cut -f2 "$tmp/keys.tsv" | sort -u | wc -l)" -eq 6

# The old queue sliced a prefix off the new list, so a mutant added in an
# early file while the walk was in a later one was never run.
printf '%s\n' 'fn zero() { a * b }' 'fn one() { a + b }' 'fn two() { a + b }' 'x == y' 'x == y' >"$src/early.rs"
z="$E:1:15: replace * with + in zero"
printf '%s\n' "$z" "$E:2:14: replace + with - in one" "$E:3:14: replace + with - in two" \
  "$E:4:3: replace == with != in f" "$E:5:3: replace == with != in f" "$l1" "$l2" >"$tmp/list2.txt"
queue "$tmp/list2.txt" "$tmp/l.tsv" 2026-01-02 >/dev/null
assert_ok "a mutant added in an early file is queued ahead of older new work" \
  test "$(cat "$tmp/fresh.txt")" = "$(printf '%s\n' "$z" "$l2")"
assert_ok "a moved line keeps its row" \
  test "$(row "$E:2:14: replace + with - in one" 3)" = 2026-01-01
assert_ok "a listed mutant has one row and nothing else does" \
  test "$(grep -vc '^#' "$tmp/l.tsv")" -eq 7

# An edited line is a new mutant and its old row goes.
printf '%s\n' 'fn zero() { a * b }' 'fn one() { a + c }' 'fn two() { a + b }' 'x == y' 'x == y' >"$src/early.rs"
queue "$tmp/list2.txt" "$tmp/l.tsv" 2026-01-03 >/dev/null
assert_ok "an edited line is new" \
  test "$(head -n 1 "$tmp/fresh.txt")" = "$E:2:14: replace + with - in one"
assert_ok "the row of the text that was edited away is dropped" \
  test "$(grep -vc '^#' "$tmp/l.tsv")" -eq 7

# A list with no mutants is a broken listing, not a finished ledger.
cp "$tmp/l.tsv" "$tmp/before.tsv"
echo 'nothing here' >"$tmp/no-list.txt"
assert_fail_quiet "a list with no mutants is refused" queue "$tmp/no-list.txt" "$tmp/l.tsv" 2026-01-03
assert_ok "and the ledger is unchanged" cmp -s "$tmp/before.tsv" "$tmp/l.tsv"
queue "$tmp/list2.txt" "$tmp/l.tsv" 2026-01-03 >/dev/null

# Outcomes. Names: z a crate catch, one a dependent catch, two a dependent
# miss, d1 a dependent timeout, d2 no dependent line, l1 a crate timeout.
one="$E:2:14: replace + with - in one"
two="$E:3:14: replace + with - in two"
d1="$E:4:3: replace == with != in f"
d2="$E:5:3: replace == with != in f"
printf '%s\n' "$z" "$one" "$two" "$d1" "$d2" >"$tmp/slice.txt"
cat >"$tmp/p1.log" <<EOF
unviable $l2 in 1s build
MISSED   $l1 in 1s build + 1s test
caught   $z in 6s build + 12s test
MISSED   $one in 6s build + 12s test
MISSED   $two in 6s build + 12s test
MISSED   $d1 in 6s build + 12s test
MISSED   $d2 in 6s build + 12s test
EOF
cat >"$tmp/p2.log" <<EOF
caught   $one in 9s build + 40s test
MISSED   $two in 9s build + 41s test
TIMEOUT  $d1 in 9s build + 400s test
EOF
due() { # today
  python3 "$PY" due --ledger "$tmp/l.tsv" --keys "$tmp/keys.tsv" --today "$1" \
    --slice "$tmp/slice.txt" --phase1 "$tmp/p1.log"
}
assert_ok "every first miss is due for the dependents, in slice order" \
  test "$(due 2026-01-03)" = "$(printf '%s\n' "$one" "$two" "$d1" "$d2")"
: >"$tmp/m.txt"
done_n="$(record 2026-01-03 "$tmp/slice.txt" "$tmp/p1.log" "$tmp/p2.log" --has-dependents --cut)"
assert_ok "record prints how many requested names have a crate result" test "$done_n" = 5
assert_ok "a crate catch is caught" test "$(row "$z" 2)" = caught
assert_ok "a dependent catch is caught" test "$(row "$one" 2)" = caught
assert_ok "a dependent miss is missed" test "$(row "$two" 2)" = missed
assert_ok "a dependent timeout is missed" test "$(row "$d1" 2)" = missed
assert_ok "a miss the dependents did not reach is unverified" test "$(row "$d2" 2)" = unverified
assert_ok "the miss list holds confirmed misses only, with the dependent line when it missed" \
  test "$(cat "$tmp/m.txt")" = "$(printf '%s\n' \
    "MISSED   $two in 9s build + 41s test" "MISSED   $d1 in 6s build + 12s test")"
assert_ok "an unrequested crate result is recorded" test "$(row "$l2" 2)" = unviable
assert_ok "an unrequested crate miss leaves the row for its own turn" test "$(row "$l1" 2)" = untested
assert_ok "a confirmed miss records when the dependents ran" test "$(row "$two" 5)" = 2026-01-03

queue "$tmp/list2.txt" "$tmp/l.tsv" 2026-01-04 >/dev/null
assert_ok "an unverified miss is first in the next job" test "$(cat "$tmp/fresh.txt")" = "$d2"
assert_ok "the backlog runs the least recently tested first" \
  test "$(head -n 1 "$tmp/backlog.txt")" = "$l1"

# A crate with no dependents: the crate result is the verdict.
printf '%s\n' "$d2" >"$tmp/one.txt"
: >"$tmp/m.txt"
record 2026-01-04 "$tmp/one.txt" "$tmp/p1.log" >/dev/null
assert_ok "a miss in a crate with no dependents is missed" test "$(row "$d2" 2)" = missed
assert_ok "and it is listed" grep -qF "$d2" "$tmp/m.txt"
assert_ok "once the crate gains a dependent, the miss is due" \
  test "$(python3 "$PY" due --ledger "$tmp/l.tsv" --keys "$tmp/keys.tsv" --today 2026-01-05 \
    --slice "$tmp/one.txt" --phase1 "$tmp/p1.log")" = "$d2"

# Known misses.
due_has() { due "$1" | grep -qxF "$two"; }
assert_fail "59 days after the dependents missed it, a known miss is carried" due_has 2026-03-03
assert_ok "60 days after, the dependents run again" due_has 2026-03-04
printf '%s\n' "$two" >"$tmp/one.txt"
: >"$tmp/m.txt"
record 2026-02-01 "$tmp/one.txt" "$tmp/p1.log" "" --has-dependents >/dev/null
assert_ok "a carried miss is still listed, and says when the dependents ran" \
  test "$(cat "$tmp/m.txt")" = "MISSED   $two in 6s build + 12s test (carried, dependents last ran 2026-01-03)"
assert_ok "carrying does not renew the dependents date" test "$(row "$two" 5)" = 2026-01-03
printf 'caught   %s in 6s build + 12s test\n' "$two" >"$tmp/p1c.log"
: >"$tmp/m.txt"
record 2026-02-02 "$tmp/one.txt" "$tmp/p1c.log" "" --has-dependents >/dev/null
assert_ok "a crate catch closes a known miss" \
  test "$(row "$two" 2)$(cat "$tmp/m.txt")" = caught

# No result. A deadline says nothing about the mutant. A run that ended by
# itself without a line for it does, twice in a row.
printf '%s\n' "$z" >"$tmp/one.txt"
: >"$tmp/none.log"
record 2026-02-03 "$tmp/one.txt" "$tmp/none.log" "" --has-dependents --cut >/dev/null
assert_ok "a mutant the deadline cut off is unchanged" test "$(row "$z" 2)$(row "$z" 6)" = caught0
record 2026-02-03 "$tmp/one.txt" "$tmp/none.log" "" --has-dependents >/dev/null
assert_ok "one run with no result is counted" test "$(row "$z" 2)$(row "$z" 6)" = caught1
record 2026-02-04 "$tmp/one.txt" "$tmp/none.log" "" --has-dependents >/dev/null
assert_ok "two in a row is stuck" test "$(row "$z" 2)" = stuck
queue "$tmp/list2.txt" "$tmp/l.tsv" 2026-02-05 >/dev/null
assert_ok "a stuck mutant goes to the end of the backlog" test "$(tail -n 1 "$tmp/backlog.txt")" = "$z"
health="$(python3 "$PY" health --ledger "$tmp/l.tsv" --today 2026-02-05)"
assert_ok "health names a stuck mutant" grep -qF 'replace * with + in zero' <<<"$health"
record 2026-02-06 "$tmp/one.txt" "$tmp/p1.log" "" --has-dependents >/dev/null
assert_ok "a result clears the count" test "$(row "$z" 2)$(row "$z" 6)" = caught0
printf '%s\n' "$one" >"$tmp/one.txt"
for day in 07 08; do
  record "2026-02-$day" "$tmp/one.txt" "$tmp/p1.log" "$tmp/none.log" --has-dependents >/dev/null
done
assert_ok "dependents that end twice with no result do not hold the queue" \
  test "$(row "$one" 2)" = stuck

cat >"$tmp/h.tsv" <<'EOF'
k1	new	2026-01-01			0	crates/a.rs	replace a in f
k2	new	2026-01-09			0	crates/a.rs	replace b in f
k3	unverified	2026-01-01	2026-01-09		0	crates/a.rs	replace c in f
k4	missed	2026-01-01	2026-01-09	2026-01-09	0	crates/a.rs	replace d in f
k5	caught	2026-01-01	2026-01-10		0	crates/a.rs	replace e in f
k6	caught	2026-01-01	2025-12-01		0	crates/a.rs	replace g in f
k7	untested	2026-01-01			0	crates/a.rs	replace h in f
k8	untested	2026-01-01			0	crates/a.rs	replace i in f
EOF
health="$(python3 "$PY" health --ledger "$tmp/h.tsv" --today 2026-01-11)"
assert_ok "health reports the new queue and the age of its oldest mutant" \
  grep -qx 'New: 2 untested, oldest 10 days.' <<<"$health"
assert_ok "health reports unfinished misses" grep -qx 'Unverified: 1.' <<<"$health"
assert_ok "health reports open misses" grep -qx 'Missed: 1.' <<<"$health"
# Three mutants on two dates in the last week, eight in the ledger.
assert_ok "health reports the days for one pass" \
  grep -qx 'Pace: 1.5 mutants/night over 2 nights. One full pass is about 5.3 days.' <<<"$health"
assert_ok "health does not invent a pace" \
  grep -qx 'Pace: nothing tested in the last 7 days.' \
  <<<"$(python3 "$PY" health --ledger "$tmp/h.tsv" --today 2026-06-01)"
printf 'k1\tnew\n' >"$tmp/torn.tsv"
assert_fail_quiet "a torn ledger row is refused" \
  python3 "$PY" health --ledger "$tmp/torn.tsv" --today 2026-01-11

# Which test caught it. cargo-mutants names one log per mutant.
mkdir -p "$tmp/mo/log"
printf '%s\n' 'test a::quiet ... ok' 'test a::journey ... FAILED' 'test b::other ... FAILED' >"$tmp/mo/log/c.log"
printf '%s\n' 'error: test failed, to rerun pass `-p x`' >"$tmp/mo/log/d.log"
cat >"$tmp/mo/outcomes.json" <<EOF
{"outcomes":[
 {"scenario":"Baseline","summary":"Success","log_path":"log/b.log"},
 {"scenario":{"Mutant":{"name":"$one"}},"summary":"CaughtMutant","log_path":"log/c.log"},
 {"scenario":{"Mutant":{"name":"$d1"}},"summary":"CaughtMutant","log_path":"log/d.log"},
 {"scenario":{"Mutant":{"name":"$two"}},"summary":"MissedMutant","log_path":"log/m.log"}]}
EOF
assert_ok "each dependent catch names the tests that failed" \
  test "$(python3 "$PY" catches --dir "$tmp/mo")" = "$(printf '%s\t%s\n' \
    "$one" 'a::journey, b::other' "$d1" 'no failing test in the log')"
echo '{"outcomes":[{"scen' >"$tmp/mo/outcomes.json"
assert_ok "a report killed in the middle of a write does not stop the job" \
  test "$(python3 "$PY" catches --dir "$tmp/mo")" = "unreadable outcomes.json"
echo '{"outcomes":[{"scenario":{"Mutant":{}},"summary":"CaughtMutant","log_path":"log/c.log"},
  {"scenario":{"Mutant":{"name":"n"}},"summary":"CaughtMutant","log_path":"log/gone.log"}]}' >"$tmp/mo/outcomes.json"
assert_ok "a report in another shape does not stop the job" \
  test "$(python3 "$PY" catches --dir "$tmp/mo")" = "unreadable outcomes.json"
assert_ok "no outcomes file is no catches" test -z "$(python3 "$PY" catches --dir "$tmp/empty")"

# Code this host does not compile.
c="$tmp/cfgtree/crates/a/src"
mkdir -p "$c/win"
cat >"$c/lib.rs" <<'EOF'
#[cfg(windows)]
mod only_win;
#[cfg(windows)]
mod win;
mod both;
#[cfg(unix)]
fn f() { 1 + 1 }
#[cfg(windows)]
#[inline]
fn f() { 1 + 1 }
fn g() {
    #[cfg(not(unix))]
    {
        let s = "}"; // }
        1 + 1;
    }
    #[cfg(unix)]
    {
        1 + 1;
    }
    1 + 1
}
#[cfg(any(windows, all(unix, target_os = "macos")))]
fn h() { 1 + 1 }
#[cfg(feature = "testutil")]
fn i() { 1 + 1 }
#[cfg(feature = "write-probe")]
fn j() { 1 + 1 }
#[cfg(debug_assertions)]
fn k() { 1 + 1 }
#[cfg(loom)]
fn l() { 1 + 1 }
#[cfg(all(loom, windows))]
fn m<'a>(x: &'a str) { 1 + 1 }
fn n() { 1 + 1 }
#[cfg(windows)]
pub(crate) unsafe extern "C" fn o<K, V>(k: K) -> Result<V, E> {
    1 + 1
}
struct S {
    #[cfg(windows)]
    p: T,
    q: [u8; 1 + 1],
}
struct W(
    #[cfg(windows)]
    pub unsafe extern "C" fn(u32, u32) -> u32,
    [u8; 1 + 1],
);
const P: [usize; 1] = [
    #[cfg(windows)]
    const { 2 },
    1 + 1,
];
#[cfg(windows)]
pub const Q: Pair<A, B> =
    1 + 1;
EOF
echo '1 + 1' | tee "$c/only_win.rs" "$c/both.rs" "$c/win/deep.rs" >/dev/null
echo 'mod deep;' >"$c/win/mod.rs"
printf '%s\n' '#![cfg(windows)]' '1 + 1' >"$c/inner.rs"
printf '%s\n' unix debug_assertions 'target_os="linux"' 'target_arch="x86_64"' >"$tmp/rustc.cfg"
(cd "$tmp/cfgtree" && grep -n '1 + 1' -r crates | sort -t: -k1,1 -k2,2n) |
  awk -F: '{print $1 ":" $2 ":3: replace + with - in f"}' >"$tmp/cfg-list.txt"
kept="$(python3 "$CFG" --list "$tmp/cfg-list.txt" --rustc-cfg "$tmp/rustc.cfg" --root "$tmp/cfgtree" 2>"$tmp/cfg.err" |
  sed 's/:3: .*//; s,crates/a/src/,,' | tr '\n' ' ')"
# lib.rs keeps unix f (7), the unix block (19), g's tail (21), testutil (26),
# debug (30), an unknown cfg (32), n (35), and the field after a dropped
# one (43). A function type and a const block are not items: what follows
# them is kept (48, 53).
assert_ok "only code a false cfg removes is dropped" \
  test "$kept" = "both.rs:1 lib.rs:7 lib.rs:19 lib.rs:21 lib.rs:26 lib.rs:30 lib.rs:32 lib.rs:35 lib.rs:43 lib.rs:48 lib.rs:53 "
assert_ok "the dropped count is logged" grep -q 'dropped 10 of 21' "$tmp/cfg.err"

angled='crates/rbitcoin-esplora/src/handlers.rs:1504:5: replace sat_vb -> Option<f64> with None'
re_out="$(python3 "$PY" re "$angled")"
assert_ok "regex is anchored" bash -c '[[ "$1" == ^* && "$1" == *\$ ]]' _ "$re_out"
assert_ok "angle brackets stay literal" bash -c 'printf "%s\n" "$1" | grep -F -q "Option<f64>"' _ "$re_out"
assert_ok "hyphen and dot are escaped" bash -c 'printf "%s\n" "$1" | grep -F -q "rbitcoin\\-esplora" && printf "%s\n" "$1" | grep -F -q "handlers\\.rs"' _ "$re_out"

pipes='crates/a.rs:1:1: replace && with || in f'
pipe_re="$(python3 "$PY" re "$pipes")"
assert_ok "pipes are escaped" bash -c '[[ "$1" == *\\\|\\\|* ]]' _ "$pipe_re"

cat >"$tmp/queue.txt" <<'EOF'
crates/a/src/lib.rs:1:1: replace a in f
crates/a/src/lib.rs:2:1: replace b in f
crates/b/src/lib.rs:3:1: replace c in f
EOF
batch="$(python3 "$PY" file-batch --queue "$tmp/queue.txt" --offset 0 --cap 10)"
assert_ok "file batch stays on the first path" test "$batch" = "$(printf '%s\n' \
  'crates/a/src/lib.rs:1:1: replace a in f' \
  'crates/a/src/lib.rs:2:1: replace b in f')"
capped="$(python3 "$PY" file-batch --queue "$tmp/queue.txt" --offset 0 --cap 1)"
assert_ok "file batch honors the cap" test "$capped" = "crates/a/src/lib.rs:1:1: replace a in f"
next_file="$(python3 "$PY" file-batch --queue "$tmp/queue.txt" --offset 2 --cap 10)"
assert_ok "file batch offset reaches the next path" test "$next_file" = "crates/b/src/lib.rs:3:1: replace c in f"

# Half of every job's budget is the new-mutant window. A batch already started
# may finish after that mark; the next batch is backlog. Names below are
# one file each so a cap of 1 is one cargo invocation.
cat >"$tmp/new-q.txt" <<'EOF'
crates/new/a.rs:1:1: replace a with b in n1
crates/new/b.rs:2:1: replace a with b in n2
crates/new/c.rs:3:1: replace a with b in n3
crates/new/d.rs:4:1: replace a with b in n4
EOF
cat >"$tmp/old-q.txt" <<'EOF'
crates/old/a.rs:1:1: replace a with b in o1
crates/old/b.rs:2:1: replace a with b in o2
crates/old/c.rs:3:1: replace a with b in o3
crates/old/d.rs:4:1: replace a with b in o4
crates/old/e.rs:5:1: replace a with b in o5
crates/old/f.rs:6:1: replace a with b in o6
EOF

sched="$(python3 "$PY" schedule --fresh "$tmp/new-q.txt" --backlog "$tmp/old-q.txt" \
  --budget 1000 --batch-sec 200 --cap 1)"
assert_ok "both sides: after half the budget the names are backlog" \
  python3 -c '
import sys
rows = [line.split("\t", 2) for line in sys.argv[1].splitlines()]
half = 500
after = [r for r in rows if int(r[1]) >= half]
before = [r for r in rows if int(r[1]) < half]
assert after and all(r[0] == "backlog" for r in after), after
assert before and all(r[0] == "fresh" for r in before), before
assert any(r[0] == "fresh" and int(r[1]) + 200 > half for r in before), before
' "$sched"

cross="$(python3 "$PY" schedule --fresh "$tmp/new-q.txt" --backlog "$tmp/old-q.txt" \
  --budget 1000 --batch-sec 400 --cap 1)"
assert_ok "a batch that started before half stays new" \
  python3 -c '
import sys
rows = [line.split("\t", 2) for line in sys.argv[1].splitlines()]
by = {int(r[1]): r[0] for r in rows}
assert by[0] == "fresh" and by[400] == "fresh" and by[800] == "backlog", rows
' "$cross"

cat >"$tmp/one-new.txt" <<'EOF'
crates/new/a.rs:1:1: replace a with b in n1
EOF
early="$(python3 "$PY" schedule --fresh "$tmp/one-new.txt" --backlog "$tmp/old-q.txt" \
  --budget 1000 --batch-sec 200 --cap 1)"
assert_ok "unused new time goes to the backlog immediately" \
  python3 -c '
import sys
rows = [line.split("\t", 2) for line in sys.argv[1].splitlines()]
assert rows[0][0] == "fresh" and int(rows[0][1]) == 0, rows
assert rows[1][0] == "backlog" and int(rows[1][1]) == 200, rows
' "$early"

: >"$tmp/empty-q.txt"
empty_new="$(python3 "$PY" schedule --fresh "$tmp/empty-q.txt" --backlog "$tmp/old-q.txt" \
  --budget 1000 --batch-sec 200 --cap 1)"
assert_ok "empty new schedules backlog immediately" \
  python3 -c '
import sys
rows = [line.split("\t", 2) for line in sys.argv[1].splitlines()]
assert rows and rows[0][0] == "backlog" and int(rows[0][1]) == 0, rows
assert all(r[0] == "backlog" for r in rows), rows
' "$empty_new"

empty_old="$(python3 "$PY" schedule --fresh "$tmp/new-q.txt" --backlog "$tmp/empty-q.txt" \
  --budget 1000 --batch-sec 200 --cap 1)"
assert_ok "empty backlog keeps scheduling new past half" \
  python3 -c '
import sys
rows = [line.split("\t", 2) for line in sys.argv[1].splitlines()]
assert rows and all(r[0] == "fresh" for r in rows), rows
assert any(int(r[1]) >= 500 for r in rows), rows
' "$empty_old"

cat >"$tmp/meta.json" <<'EOF'
{
  "packages": [
    {
      "name": "rbitcoin-primitives",
      "manifest_path": "/work/crates/rbitcoin-primitives/Cargo.toml",
      "dependencies": []
    },
    {
      "name": "rbitcoin-query",
      "manifest_path": "/work/crates/rbitcoin-query/Cargo.toml",
      "dependencies": [
        {"name": "rbitcoin-primitives", "kind": null}
      ]
    },
    {
      "name": "rbitcoin-mempool",
      "manifest_path": "/work/crates/rbitcoin-mempool/Cargo.toml",
      "dependencies": [
        {"name": "rbitcoin-primitives", "kind": "normal"}
      ]
    },
    {
      "name": "rbitcoin-net",
      "manifest_path": "/work/crates/rbitcoin-net/Cargo.toml",
      "dependencies": [
        {"name": "rbitcoin-primitives", "kind": "normal"},
        {"name": "rbitcoin-mempool", "kind": "normal"},
        {"name": "build-only", "kind": "build"}
      ]
    },
    {
      "name": "rbitcoin-node",
      "manifest_path": "/work/crates/rbitcoin-node/Cargo.toml",
      "dependencies": [
        {"name": "rbitcoin-net", "kind": "dev"}
      ]
    },
    {
      "name": "rbitcoin-bench",
      "manifest_path": "/work/crates/rbitcoin-bench/Cargo.toml",
      "dependencies": [
        {"name": "rbitcoin-net", "kind": "normal"}
      ]
    },
    {
      "name": "build-only",
      "manifest_path": "/work/crates/build-only/Cargo.toml",
      "dependencies": []
    }
  ]
}
EOF
pkg="$(python3 "$PY" package-for --metadata "$tmp/meta.json" --path crates/rbitcoin-net/src/a.rs)"
assert_ok "a source path maps to the package that owns the manifest" \
  test "$pkg" = "rbitcoin-net"
cone="$(python3 "$PY" dependents --metadata "$tmp/meta.json" --package rbitcoin-primitives)"
assert_ok "the reverse cone is transitive through normal and dev deps" \
  test "$cone" = "$(printf '%s\n' rbitcoin-mempool rbitcoin-net rbitcoin-node rbitcoin-query)"
assert_ok "bench is not a dependent" \
  bash -c '! printf "%s\n" "$1" | grep -q rbitcoin-bench' _ "$cone"
assert_ok "a build-dependency does not put the depender in the cone" \
  bash -c '! printf "%s\n" "$1" | grep -q "^build-only$" && ! printf "%s\n" "$1" | grep -q rbitcoin-net' _ \
  "$(python3 "$PY" dependents --metadata "$tmp/meta.json" --package build-only)"
assert_ok "a crate with no reverse deps has an empty cone" \
  test -z "$(python3 "$PY" dependents --metadata "$tmp/meta.json" --package rbitcoin-node)"
assert_ok "dependent timeout is five times the measured suite" \
  test "$(python3 "$PY" dependent-timeout --seconds 16)" = 80
assert_ok "dependent timeout floors at 60 seconds" \
  test "$(python3 "$PY" dependent-timeout --seconds 4)" = 60
assert_ok "dependent timeout ceilings at 1200 seconds" \
  test "$(python3 "$PY" dependent-timeout --seconds 1000)" = 1200
assert_fail "a non-positive measurement is not a timeout" \
  python3 "$PY" dependent-timeout --seconds 0

cat >"$tmp/phase1.log" <<'EOF'
MISSED   rerun in 4s build + 8s test
MISSED   carried in 4s build + 8s test
MISSED   extra in 4s build + 8s test
TIMEOUT  slow in 6s build + 1200s test
EOF
echo rerun >"$tmp/rerun.txt"
echo already-caught >"$tmp/caught.txt"
python3 "$PY" hide-unrequested --phase1 "$tmp/phase1.log" --rerun "$tmp/rerun.txt" --caught "$tmp/caught.txt"
assert_ok "iterate skips every crate result except the misses to rerun" \
  test "$(cat "$tmp/caught.txt")" = "$(printf '%s\n' already-caught carried extra slow)"
python3 "$PY" hide-unrequested --phase1 "$tmp/phase1.log" --rerun "$tmp/rerun.txt" \
  --caught "$tmp/no-such-caught.txt"
assert_ok "hide does not create a caught.txt the crate run never wrote" \
  test ! -f "$tmp/no-such-caught.txt"

NIGHTLY="$ROOT/scripts/mutants-nightly.sh"
TOML="$ROOT/.cargo/mutants.toml"
for glob in \
  'crates/rbitcoin-bench/**/*.rs' \
  'crates/rbitcoin-test/**/*.rs' \
  '**/testutil.rs' \
  '**/write_probe.rs' \
  '**/src/main.rs'; do
  assert_ok "nightly excludes $glob" \
    grep -Fq -- "--exclude '$glob'" "$NIGHTLY"
  assert_ok "mutants.toml excludes $glob" \
    grep -Fq -- "\"$glob\"" "$TOML"
done
for pat in \
  'replace && with \|\|' \
  'replace \|\| with &&'; do
  assert_ok "nightly excludes-re $pat" \
    grep -Fq -- "--exclude-re '$pat'" "$NIGHTLY"
  assert_ok "mutants.toml excludes-re $pat" \
    grep -Fq -- "'$pat'" "$TOML"
done
assert_ok "nightly list passes EXCLUDE_ARGS" \
  grep -Fq -- '"${EXCLUDE_ARGS[@]}" --list' "$NIGHTLY"
assert_ok "every nightly cargo mutants run passes EXCLUDE_ARGS" \
  test "$(grep -Fc -- '"${EXCLUDE_ARGS[@]}"' "$NIGHTLY")" -eq 4
WF="$ROOT/.github/workflows/mutants.yml"
CI="$ROOT/.github/workflows/ci.yml"
assert_ok "nightly cron is 00:47 UTC" \
  grep -q 'cron: "47 0 \* \* \*"' "$WF"
assert_ok "workflow_dispatch remains" \
  grep -q 'workflow_dispatch:' "$WF"
assert_ok "ci does not run the nightly mutants script" \
  bash -c '! grep -q mutants-nightly.sh "$1"' _ "$CI"
assert_ok "nightly uses the queue regex helper" \
  grep -q 'QUEUE_PY" re' "$NIGHTLY"
assert_ok "nightly examines one file" \
  grep -q -- '--file' "$NIGHTLY"
assert_ok "nightly batches by file" \
  grep -q 'QUEUE_PY" file-batch' "$NIGHTLY"
assert_ok "nightly asks which side the next batch is" \
  grep -q 'QUEUE_PY" next-side' "$NIGHTLY"
assert_ok "nightly drops uncompiled mutants before it queues" \
  awk '/mutants_cfg.py/{c=NR} /QUEUE_PY" queue/{q=NR} END{exit !(c && q && c<q)}' "$NIGHTLY"
assert_ok "nightly keeps the names of the tests that caught" \
  grep -q 'QUEUE_PY" catches' "$NIGHTLY"
assert_ok "a batch cut by the deadline is recorded before the job stops" \
  awk '/QUEUE_PY" record/{r=NR} /budget exhausted/{t=NR} END{exit !(r && t && r<t)}' "$NIGHTLY"
assert_ok "a batch is recorded before the dependents' catch report is read" \
  awk '/QUEUE_PY" record/{r=NR} /QUEUE_PY" catches/{c=NR} END{exit !(r && c && r<c)}' "$NIGHTLY"
assert_ok "crate run, pread rerun, and dependent run are separate cargo mutants commands" \
  python3 -c '
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text()
cmds = []
buf = []
for line in text.splitlines():
    if buf:
        buf.append(line)
        if not line.rstrip().endswith("\\"):
            cmds.append(" ".join(part.strip().strip("\\") for part in buf))
            buf = []
        continue
    if "cargo mutants" in line and "--list" not in line and not line.lstrip().startswith("#"):
        if line.rstrip().endswith("\\"):
            buf = [line]
        else:
            cmds.append(line.strip())
runs = [c for c in cmds if "cargo mutants" in c and "--list" not in c]
assert len(runs) == 3, runs
phase1, pread, phase2 = runs
assert "RBITCOIN_IO=pread" in pread, pread
assert "--test-package \"$pkg\"" in pread and "--iterate" in pread, pread
# Unmutated tests that fail under pread must not read as a catch.
assert "--baseline=skip" not in pread and "--timeout" not in pread, pread
assert "RBITCOIN_IO" not in phase1 + phase2, (phase1, phase2)
assert "--test-package" in phase1, phase1
assert "--baseline=skip" not in phase1, phase1
assert "--test-workspace" not in phase1, phase1
assert "--timeout" not in phase1, phase1
assert "--baseline=skip" in phase2, phase2
assert "--timeout" in phase2, phase2
assert "--iterate" in phase2, phase2
assert "--iterate" not in phase1, phase1
assert "--output" in phase1 and "--output" in phase2, (phase1, phase2)
assert "--test-workspace" not in phase2, phase2
assert "${dep_args[@]}" in phase2, phase2
assert "dep_args+=(--test-package" in text
for needle in ("package-for", "dependents", "dependent-timeout", "due", "record", "hide-unrequested"):
    assert needle in text, needle
assert "--test-workspace" not in text
assert "workspace-baseline.log" in text
assert "show_baseline_failure" in text
assert "grep -m 40" in text
assert "tail -n 80 \"$OUT/workspace-baseline.log\"" in text
assert "cat \"$OUT/workspace-baseline.log\"" not in text
' "$NIGHTLY"

# The whole job against a stub cargo. The stub answers --list, metadata, the
# baseline, and each mutants run from files, and logs the runs.
job="$tmp/job"
mkdir -p "$job/bin" "$job/repo/scripts" "$job/repo/crates/a/src" "$job/repo/crates/b/src"
cp "$ROOT"/scripts/mutants-nightly.sh "$ROOT"/scripts/mutants_*.py "$job/repo/scripts/"
printf '%s\n' 'a + a' 'b + b' 'c + c' '#[cfg(windows)]' 'fn w() { d + d }' >"$job/repo/crates/a/src/lib.rs"
printf '%s\n' 'e + e' >"$job/repo/crates/b/src/lib.rs"
git -C "$job/repo" init -q -b master
git -C "$job/repo" add -A
git -C "$job/repo" -c user.name=t -c user.email=t@example.com commit -q -m seed
printf '%s\n' '#!/usr/bin/env bash' 'printf "%s\n" unix "target_os=\"linux\""' >"$job/bin/rustc"
cat >"$job/bin/cargo" <<'EOF'
#!/usr/bin/env bash
case "$1" in
  test) exit 0 ;;
  metadata)
    echo '{"packages":[{"name":"rbitcoin-store","manifest_path":"/w/crates/a/Cargo.toml","dependencies":[]},
      {"name":"b","manifest_path":"/w/crates/b/Cargo.toml","dependencies":[{"name":"rbitcoin-store","kind":null}]}]}'
    exit 0 ;;
esac
args=" $* "
if [[ "$args" == *" --list "* ]]; then
  for i in 1 2 3; do echo "crates/a/src/lib.rs:$i:3: replace + with - in f"; done
  echo "crates/a/src/lib.rs:5:12: replace + with - in w"
  echo "crates/b/src/lib.rs:1:3: replace + with - in g"
  exit 0
fi
out="" regexes=()
while (($#)); do
  case "$1" in --output) out=$2 ;; --re) regexes+=("$2") ;; esac
  shift
done
if [[ -n "${RBITCOIN_IO:-}" ]]; then phase=$RBITCOIN_IO
elif [[ "$args" == *" --iterate "* ]]; then phase=deps; else phase=crate; fi
mkdir -p "$out/mutants.out/log"
: >>"$out/mutants.out/caught.txt"
for re in "${regexes[@]}"; do
  name="$(printf '%s' "${re:1:-1}" | sed 's/\\\(.\)/\1/g')"
  echo "$phase $name" >>"$STUB/runs"
  kind="$(awk -F'\t' -v p="$phase" -v n="$name" '$1 == p && index(n, $2) == 1 {print $3}' "$STUB/answers")"
  [[ "$kind" == CUT ]] && touch "$STUB/cut" && exit 1
  [[ -n "$kind" ]] && echo "$kind $name in 1s build + 1s test"
  if [[ "$phase $kind" == "crate caught" ]]; then
    echo 'test a::crate_only ... FAILED' >"$out/mutants.out/log/y.log"
    printf '{"outcomes":[{"scenario":{"Mutant":{"name":"%s"}},"summary":"CaughtMutant","log_path":"log/y.log"}]}' \
      "$name" >"$out/mutants.out/outcomes.json"
  fi
  if [[ "$phase $kind" =~ ^(deps|pread)\ caught$ ]]; then
    echo "test $phase::journey ... FAILED" >"$out/mutants.out/log/x.log"
    printf '{"outcomes":[{"scenario":{"Mutant":{"name":"%s"}},"summary":"CaughtMutant","log_path":"log/x.log"}]}' \
      "$name" >"$out/mutants.out/outcomes.json"
  fi
done
exit 2
EOF
# timeout(1), with the deadline where the stub cargo says it is.
cat >"$job/bin/timeout" <<'EOF'
#!/usr/bin/env bash
shift 3
"$@"
ec=$?
if [[ -e "$STUB/cut" ]]; then rm "$STUB/cut"; exit 124; fi
exit "$ec"
EOF
chmod +x "$job"/bin/*
nightly() {
  : >"$job/runs"
  STUB="$job" PATH="$job/bin:$PATH" MUTANTS_BUDGET_SEC=1000 MUTANTS_OUT="$job/out" \
    bash "$job/repo/scripts/mutants-nightly.sh" >"$job/log" 2>&1
}
statuses() { grep -v '^#' "$job/out/ledger.tsv" | cut -f2 | sort | tr '\n' ' '; }
A=crates/a/src/lib.rs
printf '%s\t%s\t%s\n' crate "$A:1:" caught crate "$A:2:" MISSED crate "$A:3:" MISSED \
  crate crates/b/src/lib.rs:1: MISSED deps "$A:2:" caught deps "$A:3:" MISSED \
  pread "$A:2:" MISSED pread "$A:3:" MISSED >"$job/answers"
assert_ok "a whole job runs" nightly
assert_ok "the job runs each compiled mutant once and reruns crate misses only" \
  test "$(sort "$job/runs")" = "$(printf '%s\n' \
    "crate $A:1:3: replace + with - in f" "crate $A:2:3: replace + with - in f" \
    "crate $A:3:3: replace + with - in f" "crate crates/b/src/lib.rs:1:3: replace + with - in g" \
    "deps $A:2:3: replace + with - in f" "deps $A:3:3: replace + with - in f" \
    "pread $A:2:3: replace + with - in f" "pread $A:3:3: replace + with - in f")"
assert_ok "the job lists the confirmed misses" \
  test "$(cut -d' ' -f2 "$job/out/missed.txt")" = "$(printf '%s\n' "$A:3:3:" crates/b/src/lib.rs:1:3:)"
assert_ok "the job names the test behind a dependent catch" \
  test "$(cat "$job/out/deps-catches.txt")" = "$A:2:3: replace + with - in f"$'\t''deps::journey'
sed -i "/^deps\t/d" "$job/answers"
rm "$job/out/ledger.tsv"
assert_ok "a dependent run that reports nothing does not fail the job" nightly
assert_ok "and the crate's own catches are not reported as the dependents'" \
  test ! -s "$job/out/deps-catches.txt"
printf '%s\t%s\t%s\n' deps "$A:2:" caught deps "$A:3:" MISSED >>"$job/answers"
rm "$job/out/ledger.tsv"
nightly
assert_ok "a second job carries the known miss" nightly
assert_ok "and does not run its dependents" bash -c '! grep -q "^deps .*:3:3:" "$1"' _ "$job/runs"
assert_ok "and still lists it" grep -q ':3:3: .*(carried, dependents last ran ' "$job/out/missed.txt"

assert_ok "or its pread rerun" bash -c '! grep -q "^pread .*:3:3:" "$1"' _ "$job/runs"

# The store's suite again, on the libc backend. A catch there, or a hang, is
# the crate's own, so the dependents do not run.
break_queue() { # subcommand: mutants_queue.py fails when asked for it
  printf '%s\n' 'import runpy, sys' "if sys.argv[1] == '$1': sys.exit(3)" \
    "sys.argv[0] = '$job/queue.py'" "runpy.run_path('$job/queue.py', run_name='__main__')" \
    >"$job/repo/scripts/mutants_queue.py"
}
pread_says() { # answer for line 2, answer for line 3; a new ledger
  sed -i "/^pread\t/d" "$job/answers"
  printf '%s\t%s\t%s\n' pread "$A:2:" "$1" pread "$A:3:" "$2" >>"$job/answers"
  rm -f "$job/out/ledger.tsv"
}
cp "$job/answers" "$job/answers.keep"
cp "$job/repo/scripts/mutants_queue.py" "$job/queue.py"
pread_says caught TIMEOUT
assert_ok "a job whose pread rerun catches every miss runs" nightly
assert_ok "a pread catch and a pread hang are caught" \
  test "$(statuses)" = "caught caught caught missed "
assert_ok "and no dependent runs on them" bash -c '! grep -q "^deps " "$1"' _ "$job/runs"
assert_ok "the job names the test behind a pread catch" \
  test "$(cat "$job/out/pread-catches.txt")" = "$A:2:3: replace + with - in f"$'\t''pread::journey'
rm "$job/out/ledger.tsv"
break_queue catches
assert_ok "a pread catch report that fails does not fail the job" nightly
assert_ok "or lose the batch" test "$(statuses)" = "caught caught caught missed "
cp "$job/queue.py" "$job/repo/scripts/mutants_queue.py"

pread_says caught CUT
assert_ok "a job the deadline cuts in the pread rerun succeeds" nightly
assert_ok "the finished pread result is kept, the cut one is unverified, the rest wait" \
  test "$(statuses)" = "caught caught untested unverified "

# The unmutated suite fails on pread: no results. io_uring says nothing about
# these, so they are not confirmed misses.
pread_says "" ""
assert_ok "a job whose pread rerun gives no results runs" nightly
assert_ok "a miss with no pread result is unverified" \
  test "$(statuses)" = "caught missed unverified unverified "
assert_ok "and its dependents do not run" bash -c '! grep -q "^deps " "$1"' _ "$job/runs"
nightly
assert_ok "a second job like that makes it stuck, so it does not hold the queue" \
  test "$(statuses)" = "caught missed stuck stuck "
# A struct-field delete that --re did not filter: pread ran it, the crate run did not.
printf 'MISSED   %s in 1s build + 1s test\n' "$two" >"$tmp/x1.log"
printf 'MISSED   %s in 1s build + 1s test\n' "$two" "$d1" >"$tmp/x-pread.log"
printf '%s\n' "$two" "$d1" >"$tmp/x-slice.txt"
assert_ok "a pread result for a mutant with no crate result is not a miss" \
  test "$(python3 "$PY" due --ledger "$tmp/l.tsv" --keys "$tmp/keys.tsv" --today 2027-01-01 \
    --slice "$tmp/x-slice.txt" --phase1 "$tmp/x1.log" --pread "$tmp/x-pread.log")" = "$two"
cp "$job/answers.keep" "$job/answers"

break_queue due
rm "$job/out/ledger.tsv"
assert_fail_quiet "a job that cannot list its misses fails instead of skipping the reruns" nightly
cp "$job/queue.py" "$job/repo/scripts/mutants_queue.py"

# The deadline lands inside the dependent run.
rm "$job/out/ledger.tsv"
sed -i "/^deps\t.*:3:/s/MISSED/CUT/" "$job/answers"
assert_ok "a job the deadline cuts still succeeds" nightly
assert_ok "the finished dependent result is kept, the cut one is unverified, the rest wait" \
  test "$(statuses)" = "caught caught untested unverified "
assert_ok "the cut miss is not listed" test ! -s "$job/out/missed.txt"
sed -i "s/CUT/MISSED/" "$job/answers"
assert_ok "the next job runs" nightly
assert_ok "and starts with the unverified miss" \
  test "$(head -n 1 "$job/runs")" = "crate $A:3:3: replace + with - in f"
assert_ok "and gives it a verdict" test "$(statuses)" = "caught caught missed missed "

# A crate whose suite fails alone gives no results. The next file still runs.
rm "$job/out/ledger.tsv"
sed -i "\\#^crate\t$A#d" "$job/answers"
assert_ok "a file with no results does not end the job" nightly
assert_ok "the file after it has a verdict" test "$(statuses)" = "missed untested untested untested "

awk '/^show_baseline_failure\(\) \{/,/^}$/' "$NIGHTLY" >"$tmp/show-baseline.sh"
cat >"$tmp/baseline-driver.sh" <<'EOF'
set -euo pipefail
source "$1"
OUT="$2"
show_baseline_failure "failed" 101
exit 101
EOF
mkdir -p "$tmp/empty-out"
printf '%s\n' 'running 1 test' 'test quiet ... ok' >"$tmp/empty-out/workspace-baseline.log"
set +e
bash "$tmp/baseline-driver.sh" "$tmp/show-baseline.sh" "$tmp/empty-out" >"$tmp/baseline-empty.out" 2>"$tmp/baseline-empty.err"
empty_ec=$?
set -e
assert_ok "a baseline log with no failure line still exits with cargo status" \
  test "$empty_ec" -eq 101
assert_ok "a baseline log with no failure line still prints the tail" \
  grep -q 'test quiet ... ok' "$tmp/baseline-empty.out"
mkdir -p "$tmp/fail-out"
printf '%s\n' 'test integrity::cleared_anchor_range_still_drops_the_tip ... FAILED' 'tail line' >"$tmp/fail-out/workspace-baseline.log"
set +e
bash "$tmp/baseline-driver.sh" "$tmp/show-baseline.sh" "$tmp/fail-out" >"$tmp/baseline-fail.out" 2>"$tmp/baseline-fail.err"
fail_ec=$?
set -e
assert_ok "a baseline log with a failure line exits with cargo status" \
  test "$fail_ec" -eq 101
assert_ok "a baseline log with a failure line prints that line" \
  grep -q 'cleared_anchor_range_still_drops_the_tip' "$tmp/baseline-fail.out"
assert_ok "one job budget is 4 hours" \
  grep -q 'MUTANTS_BUDGET_SEC:-14400' "$NIGHTLY"
assert_ok "missed mutants do not fail the nightly script" \
  grep -q 'MISSED (not a failure' "$NIGHTLY"
assert_ok "queued nights are not cancelled" \
  grep -q 'cancel-in-progress: false' "$WF"

assert_ok "two jobs sum to 8 hours and each timeout has 30 minutes of slack under 6 hours" \
  python3 -c '
import pathlib, sys
text = pathlib.Path(sys.argv[1]).read_text()
budgets = text.count("MUTANTS_BUDGET_SEC: \"14400\"")
timeouts = text.count("timeout-minutes: 270")
assert budgets == 2, budgets
assert timeouts == 2, timeouts
assert 14400 * 2 == 8 * 3600
assert 270 <= 360
assert 270 >= 14400 // 60 + 30
' "$WF"

assert_ok "each mutant job restores the state branch before the queue and publishes it after" \
  python3 -c '
import pathlib, sys
lines = pathlib.Path(sys.argv[1]).read_text().splitlines()
starts = [i for i, line in enumerate(lines) if line.startswith("  mutants-")]
assert len(starts) == 2, starts
starts.append(len(lines))
for a, b in zip(starts, starts[1:]):
    block = lines[a:b]
    def at(needle):
        for i, line in enumerate(block):
            if needle in line:
                return i
        return -1
    restore, run, publish = at("restore-mutants-state.sh"), at("mutants-nightly.sh"), at("publish-mutants-state.sh")
    assert 0 <= restore < run < publish, (restore, run, publish)
' "$WF"

assert_ok "artifact download is not the only ledger restore" \
  grep -q 'git fetch' "$ROOT/scripts/restore-mutants-state.sh"
assert_ok "state branch is mutants-state" \
  grep -q 'mutants-state' "$ROOT/scripts/publish-mutants-state.sh"
assert_ok "publisher refuses master" \
  grep -q 'master|main' "$ROOT/scripts/publish-mutants-state.sh"
assert_ok "publisher pushes only the state branch ref" \
  grep -q 'HEAD:${BRANCH}' "$ROOT/scripts/publish-mutants-state.sh"
assert_ok "workflow names the state branch" \
  grep -q 'MUTANTS_STATE_BRANCH: mutants-state' "$WF"
assert_ok "both jobs share one run id" \
  bash -c 'test "$(grep -c "github.run_id" "$1")" -ge 2' _ "$WF"
assert_ok "state publish has contents write" \
  grep -q 'contents: write' "$WF"

dry="$(MUTANTS_STATE_DRY_RUN=1 "$ROOT/scripts/publish-mutants-state.sh")"
assert_ok "dry-run names the state branch and the ledger" \
  grep -q 'mutants-state/ledger.tsv' <<<"$dry"
assert_ok "dry-run names the miss-list update" \
  grep -q 'missed.txt' <<<"$dry"
assert_ok "dry-run does not push" \
  grep -q 'no push' <<<"$dry"
assert_ok "dry-run does not check out or push master" \
  bash -c '! printf "%s\n" "$1" | grep -E -q "checkout master|HEAD:master|push origin master"' _ "$dry"

set +e
MUTANTS_STATE_DRY_RUN=1 MUTANTS_STATE_BRANCH=master \
  "$ROOT/scripts/publish-mutants-state.sh" >/dev/null 2>"$tmp/refuse.err"
refuse_ec=$?
set -e
assert_ok "dry-run refuses to publish master" test "$refuse_ec" -ne 0

bare="$(mktemp -d)"
git init --bare -q "$bare"
printf '%s\n' first >"$tmp/pub-ledger.tsv"
printf '%s\n' 'MISSED crates/old/a.rs:1:1: replace a with b in o1' >"$tmp/pub-missed.txt"
MUTANTS_STATE_PUBLISH=1 MUTANTS_STATE_PUSH_URL="$bare" MUTANTS_STATE_BRANCH=mutants-state \
  MUTANTS_RUN_ID=42 MUTANTS_PHASE=1 \
  "$ROOT/scripts/publish-mutants-state.sh" "$tmp/pub-ledger.tsv" "$tmp/pub-missed.txt" \
  >"$tmp/pub1.out"
printf '%s\n' 'MISSED crates/old/b.rs:2:1: replace a with b in o2' >"$tmp/pub-missed-2.txt"
printf '%s\n' second >"$tmp/pub-ledger-2.tsv"
MUTANTS_STATE_PUBLISH=1 MUTANTS_STATE_PUSH_URL="$bare" MUTANTS_STATE_BRANCH=mutants-state \
  MUTANTS_RUN_ID=42 MUTANTS_PHASE=2 \
  "$ROOT/scripts/publish-mutants-state.sh" "$tmp/pub-ledger-2.tsv" "$tmp/pub-missed-2.txt" \
  >"$tmp/pub2.out"
pub_clone="$(mktemp -d)"
git clone -q --branch mutants-state "$bare" "$pub_clone"
assert_ok "published ledger is the second job ledger" \
  grep -qx second "$pub_clone/ledger.tsv"
assert_ok "miss lines from both jobs are on the branch" \
  bash -c 'grep -q "o1" "$1/missed.txt" && grep -q "o2" "$1/missed.txt"' _ "$pub_clone"
assert_ok "publish did not create master" \
  bash -c '! git --git-dir="$1" show-ref --verify --quiet refs/heads/master' _ "$bare"
assert_ok "publish created mutants-state" \
  bash -c 'git --git-dir="$1" show-ref --verify --quiet refs/heads/mutants-state' _ "$bare"

set +e
MUTANTS_STATE_PUBLISH=1 MUTANTS_STATE_PUSH_URL="$tmp/not-a-remote" MUTANTS_STATE_BRANCH=mutants-state \
  "$ROOT/scripts/publish-mutants-state.sh" "$tmp/pub-ledger.tsv" "$tmp/pub-missed.txt" \
  >"$tmp/bad-push.out" 2>"$tmp/bad-push.err"
bad_ec=$?
set -e
assert_ok "a failed state publish exits non-zero" test "$bad_ec" -ne 0
: >"$tmp/empty-ledger.tsv"
assert_fail_quiet "an empty ledger is not published" \
  env MUTANTS_STATE_PUBLISH=1 MUTANTS_STATE_PUSH_URL="$bare" \
  "$ROOT/scripts/publish-mutants-state.sh" "$tmp/empty-ledger.tsv" "$tmp/pub-missed.txt"

# The branch ledger wins over a disagreeing artifact. Local origin, no network.
src="$(mktemp -d)"
git init -q -b master "$src"
git -C "$src" remote add origin "$bare"
echo from-artifact >"$tmp/artifact.tsv"
restore() { # artifact dest
  (cd "$src" && MUTANTS_ARTIFACT_LEDGER="$1" "$ROOT/scripts/restore-mutants-state.sh" "$2")
}
restore "$tmp/artifact.tsv" "$tmp/restored.tsv"
assert_ok "restore prefers the state branch over the artifact" \
  test "$(cat "$tmp/restored.tsv")" = second

git --git-dir="$bare" update-ref -d refs/heads/mutants-state
restore "$tmp/artifact.tsv" "$tmp/restored-art.tsv"
assert_ok "missing state branch falls back to the artifact" \
  test "$(cat "$tmp/restored-art.tsv")" = from-artifact
restore "$tmp/no-artifact.tsv" "$tmp/restored-empty.tsv"
assert_ok "missing branch and artifact start from an empty ledger" \
  bash -c 'test -f "$1" && test ! -s "$1"' _ "$tmp/restored-empty.tsv"
# An empty ledger would be published over the real one at the end of the job.
git -C "$src" remote set-url origin "$tmp/not-a-remote"
assert_fail_quiet "an unreachable state branch fails instead of starting empty" \
  restore "$tmp/artifact.tsv" "$tmp/restored-bad.tsv"

assert_ok "crates do not depend on the mutants attribute crate" \
  bash -c '! grep -R -n --include="Cargo.toml" "mutants = { version" "$1"/crates' _ "$ROOT"
assert_ok "csv mask adds the type bit" \
  grep -q '0x0000_ffff_u32.wrapping_add(type_bit)' \
  "$ROOT/crates/rbitcoin-consensus/src/script/interpreter.rs"
assert_ok "crates do not mark mutants::skip" \
  bash -c '! grep -R -n --include="*.rs" "mutants::skip" "$1"/crates' _ "$ROOT"
assert_ok "nightly list builds the mutants feature" \
  grep -q -- '--features mutants --workspace' "$NIGHTLY"
assert_ok "mutants.toml enables the mutants feature" \
  grep -q 'features = \["mutants"\]' "$TOML"
for toml in "$ROOT"/crates/*/Cargo.toml; do
  assert_ok "empty mutants feature in $(basename "$(dirname "$toml")")" \
    grep -q '^mutants = \[\]$' "$toml"
done

echo "$PASS passed, $FAIL failed"
test "$FAIL" -eq 0
