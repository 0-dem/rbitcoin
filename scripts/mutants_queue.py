#!/usr/bin/env python3
"""The nightly mutants queue, and what happened to every mutant last time.

The ledger has one row per listed mutant. Each job queues unfinished misses
first, then mutants never tested, then the rest, least recently tested
first. A file batch runs that crate's tests. A store miss runs them again on
the pread backend. A miss is then run against the packages that link the
crate, and only a miss in every one of those runs is a miss.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
from dataclasses import dataclass
from datetime import date
from pathlib import Path

HUNK = re.compile(r"^@@ -\d+(?:,\d+)? \+(\d+)(?:,(\d+))? @@")
# Rust regex meta. `<` and `>` are not in this set: `\<` and `\>` are
# word-boundary assertions in the regex crate, not literals.
RUST_META = set(r"\.+*?()|[]{}^$#&-~")
OUTCOME = re.compile(r"^(caught|MISSED|TIMEOUT|unviable)\s+(.*?)\s+in \d")
FAILED_TEST = re.compile(r"(?m)^test (\S+)(?: - should panic)? \.\.\. FAILED$")

# A known miss is not rerun against the dependents until this many days
# after they last ran on it.
CARRY_DAYS = 60
# Runs in a row that ended by themselves with no result for a mutant.
STUCK_AFTER = 2


def parse_mutant(line: str) -> tuple[str, int, str] | None:
    parts = line.split(":", 3)
    if len(parts) < 4:
        return None
    path, line_no, _col, _rest = parts
    try:
        return path, int(line_no), line
    except ValueError:
        return None


def changed_lines(diff_text: str) -> set[tuple[str, int]]:
    """New-file line numbers touched by a ``git diff -U0``."""
    path = ""
    new_line = 0
    touched: set[tuple[str, int]] = set()
    for raw in diff_text.splitlines():
        if raw.startswith("+++ b/"):
            path = raw[6:]
            continue
        if raw.startswith("+++ /dev/null"):
            path = ""
            continue
        match = HUNK.match(raw)
        if match:
            new_line = int(match.group(1))
            continue
        if not path or raw.startswith(("diff ", "index ", "--- ")):
            continue
        if raw.startswith("+"):
            touched.add((path, new_line))
            new_line += 1
        elif raw.startswith("-"):
            continue
        elif raw.startswith("\\"):
            continue
        else:
            new_line += 1
    return touched


def load_mutants(text: str) -> list[str]:
    out = []
    for raw in text.splitlines():
        line = raw.strip()
        if parse_mutant(line):
            out.append(line)
    return out


@dataclass
class Row:
    """One mutant. ``status`` is one of:

    ``new``         listed since the ledger began, no result yet
    ``untested``    already there when the ledger began, no result yet
    ``caught``      a test failed or timed out in the crate, or failed in a dependent
    ``unviable``    does not build
    ``missed``      the crate and its dependents both pass
    ``unverified``  the crate passes and a rerun it needs did not finish
    ``stuck``       ``STUCK_AFTER`` runs in a row gave no result
    """

    key: str
    status: str
    first_seen: str
    last_run: str
    deps_at: str
    tries: int
    path: str
    text: str


LEDGER_HEAD = "# key\tstatus\tfirst_seen\tlast_run\tdeps_at\ttries\tpath\tmutant\n"


def read_ledger(path: Path) -> dict[str, Row]:
    rows: dict[str, Row] = {}
    if not path.is_file():
        return rows
    for line in path.read_text().splitlines():
        if line.startswith("#") or not line:
            continue
        key, status, first_seen, last_run, deps_at, tries, source, text = line.split("\t")
        rows[key] = Row(key, status, first_seen, last_run, deps_at, int(tries), source, text)
    return rows


def write_ledger(path: Path, rows: dict[str, Row]) -> None:
    """Sorted, and replaced in one step: a killed job publishes this file."""
    body = [LEDGER_HEAD]
    for row in sorted(rows.values(), key=lambda r: (r.path, r.text, r.key)):
        fields = (row.key, row.status, row.first_seen, row.last_run, row.deps_at,
                  str(row.tries), row.path, row.text)
        body.append("\t".join(fields) + "\n")
    scratch = path.with_name(path.name + ".tmp")
    scratch.write_text("".join(body))
    scratch.replace(path)


def mutant_keys(mutants: list[str], root: Path) -> dict[str, str]:
    """Name to key, in list order.

    The key is the path, the operator text, the trimmed source line, and an
    ordinal for repeats. The line number is not in it, so an edit elsewhere
    in the file keeps the key and an edit to the line changes it.
    """
    sources: dict[str, list[str]] = {}
    seen: dict[tuple[str, str, str], int] = {}
    keys: dict[str, str] = {}
    for name in mutants:
        if name in keys:
            continue
        path, line_no, _name = parse_mutant(name)
        if path not in sources:
            sources[path] = (root / path).read_text().split("\n")
        line = sources[path][line_no - 1].strip()
        what = (path, mutant_text(name), line)
        seen[what] = seen.get(what, 0) + 1
        keys[name] = hashlib.sha256("\0".join((*what, str(seen[what]))).encode()).hexdigest()[:16]
    return keys


def mutant_text(name: str) -> str:
    return name.split(":", 3)[3].strip()


def sync_ledger(
    rows: dict[str, Row], keys: dict[str, str], changed: set[tuple[str, int]], today: str
) -> dict[str, Row]:
    """The ledger for this list. A row no longer listed is dropped.

    With no ledger, only a line in ``changed`` is new. After that a key with
    no row is new.
    """
    synced: dict[str, Row] = {}
    for name, key in keys.items():
        row = rows.get(key)
        if row is None:
            path, line_no, _name = parse_mutant(name)
            status = "new" if rows or (path, line_no) in changed else "untested"
            row = Row(key, status, today, "", "", 0, path, mutant_text(name))
        synced[key] = row
    return synced


def build_queue(rows: dict[str, Row], keys: dict[str, str]) -> tuple[list[str], list[str]]:
    """``(fresh, backlog)`` names in run order. Ties keep list order.

    Fresh is unfinished misses, then new mutants, newest first. The backlog
    is everything else, least recently tested first, with the stuck last.
    """
    def pick(*statuses: str) -> list[str]:
        return [name for name, key in keys.items() if rows[key].status in statuses]

    fresh = pick("unverified")
    fresh += sorted(pick("new"), key=lambda n: rows[keys[n]].first_seen, reverse=True)
    backlog = sorted(
        pick("untested", "caught", "unviable", "missed"), key=lambda n: rows[keys[n]].last_run
    )
    return fresh, backlog + pick("stuck")


def next_side(elapsed: int, budget: int, fresh_left: bool, backlog_left: bool) -> str:
    """Which queue the next file batch comes from.

    Fresh work goes first until half of this job's budget has elapsed. An
    empty side does not block the other. A batch already started is not
    cancelled here; the caller asks again after it finishes.
    """
    if budget < 1 or elapsed < 0:
        raise ValueError("budget")
    if fresh_left and (not backlog_left or elapsed < budget // 2):
        return "fresh"
    return "backlog" if backlog_left else ""


def schedule(
    fresh: list[str], backlog: list[str], budget: int, batch_sec: int, cap: int
) -> list[tuple[str, int, str]]:
    """Fake-clock walk used by the queue self-test, with the job's side rule.

    Each file batch starts at the current elapsed second and then advances
    the clock by ``batch_sec``.
    """
    if batch_sec < 1:
        raise ValueError("batch-sec")
    queues = {"fresh": load_mutants("\n".join(fresh)), "backlog": load_mutants("\n".join(backlog))}
    elapsed = 0
    rows: list[tuple[str, int, str]] = []
    while elapsed < budget:
        side = next_side(elapsed, budget, bool(queues["fresh"]), bool(queues["backlog"]))
        if not side:
            break
        batch = file_batch(queues[side], 0, cap)
        rows.extend((side, elapsed, name) for name in batch)
        del queues[side][: len(batch)]
        elapsed += batch_sec
    return rows


def rust_re_exact(line: str) -> str:
    """One cargo-mutants ``--list`` line, anchored for ``--re``.

    ``re.escape`` is the wrong escaper: it emits ``\\<`` and ``\\>``, and the
    Rust regex crate treats those as word boundaries.
    """
    body = "".join("\\" + c if c in RUST_META else c for c in line)
    return f"^{body}$"


def file_batch(lines: list[str], offset: int, cap: int) -> list[str]:
    """Queue lines from ``offset`` that share one path, at most ``cap``.

    cargo-mutants 27.1.0 emits ``..`` struct field deletes without applying
    ``--re``. One source file per invocation keeps that repeat inside the
    file under test.
    """
    if offset < 0 or cap < 1:
        raise ValueError("file batch")
    queued = [line.strip() for line in lines if parse_mutant(line.strip())]
    if offset >= len(queued):
        return []
    path = parse_mutant(queued[offset])[0]
    out: list[str] = []
    for line in queued[offset:]:
        if parse_mutant(line)[0] != path or len(out) >= cap:
            break
        out.append(line)
    return out


def _norm_path(path: str) -> str:
    return path.replace("\\", "/").rstrip("/")


def package_for(metadata: dict, source_path: str) -> str:
    """Package whose manifest directory contains ``source_path``.

    Manifest paths in cargo metadata are absolute. Mutant names use a path
    relative to the workspace, so a relative source matches the suffix of
    the manifest directory. The longest match wins.
    """
    src = _norm_path(source_path)
    best_name = ""
    best_len = -1
    for pkg in metadata.get("packages", []):
        manifest = _norm_path(str(pkg.get("manifest_path", "")))
        if not manifest.endswith("/Cargo.toml"):
            continue
        man_dir = manifest[: -len("/Cargo.toml")]
        score = -1
        if src == man_dir or src.startswith(man_dir + "/"):
            score = len(man_dir)
        else:
            parts = man_dir.split("/")
            for i in range(len(parts)):
                tail = "/".join(parts[i:])
                if tail and (src == tail or src.startswith(tail + "/")):
                    score = len(tail)
                    break
        if score > best_len:
            best_len = score
            best_name = str(pkg.get("name", ""))
    if best_len < 0 or not best_name:
        raise ValueError(f"no package for {source_path}")
    return best_name


def _dep_names(pkg: dict) -> set[str]:
    """Normal and dev dependency package names. Build-dependencies are not linked by tests."""
    names: set[str] = set()
    for dep in pkg.get("dependencies", []):
        kind = dep.get("kind")
        if kind not in (None, "normal", "dev"):
            continue
        name = dep.get("name")
        if name:
            names.add(str(name))
    return names


def dependents(metadata: dict, package: str) -> list[str]:
    """Packages that link ``package``, transitively, through normal or dev deps.

    The package itself is not included. ``rbitcoin-bench`` is not included
    and is not walked through.
    """
    rev: dict[str, set[str]] = {}
    for pkg in metadata.get("packages", []):
        name = str(pkg.get("name", ""))
        if not name:
            continue
        rev.setdefault(name, set())
        if name == "rbitcoin-bench":
            continue
        for dep_name in _dep_names(pkg):
            rev.setdefault(dep_name, set()).add(name)
    seen: set[str] = set()
    stack = list(rev.get(package, ()))
    out: list[str] = []
    while stack:
        name = stack.pop()
        if name in seen or name == package or name == "rbitcoin-bench":
            continue
        seen.add(name)
        out.append(name)
        stack.extend(rev.get(name, ()))
    return sorted(out)


def dependent_timeout(measured_test_seconds: int) -> int:
    """Five times a green workspace test run, floored at 60s and capped at 20 minutes."""
    if measured_test_seconds <= 0:
        raise ValueError("measured test seconds")
    return min(1200, max(60, 5 * measured_test_seconds))


def outcomes(log: str) -> dict[str, tuple[str, str]]:
    """Name to ``(kind, line)`` for every result a cargo-mutants log printed."""
    found: dict[str, tuple[str, str]] = {}
    for raw in log.splitlines():
        match = OUTCOME.match(raw.strip())
        if match:
            found[match[2]] = (match[1], raw.strip())
    return found


def with_pread(crate: dict, pread: dict | None) -> dict:
    """The crate results, with the pread rerun's in place of its misses.

    ``pread`` is None when no such run started. A miss that run gave no
    result for becomes ``UNRUN``: io_uring alone does not confirm it. A pread
    result for any other name was not asked for.
    """
    if pread is None:
        return crate
    return {
        name: pread.get(name, ("UNRUN", found[1])) if found[0] == "MISSED" else found
        for name, found in crate.items()
    }


def carried(row: Row, today: str) -> bool:
    """A known miss whose dependents ran recently enough to believe."""
    if row.status != "missed" or not row.deps_at:
        return False
    return (date.fromisoformat(today) - date.fromisoformat(row.deps_at)).days < CARRY_DAYS


def due_misses(
    rows: dict[str, Row], keys: dict[str, str], requested: list[str], crate: dict, today: str
) -> list[str]:
    """Requested crate misses to run against the dependents, in slice order."""
    return [
        name for name in requested
        if crate.get(name, ("",))[0] == "MISSED" and not carried(rows[keys[name]], today)
    ]


def hide_unrequested(crate: dict, rerun: list[str], caught_text: str) -> str:
    """Caught-list text that tells ``--iterate`` to skip names we will not rerun.

    cargo-mutants 27.1.0 still generates ``..`` struct-field deletes when
    ``--file`` is set, and ``--re`` does not filter those, so the caught list
    is what keeps them out of the dependent run.
    """
    names = [line for line in caught_text.splitlines() if line.strip()]
    names += [name for name in crate if name not in rerun]
    return "".join(name + "\n" for name in dict.fromkeys(names))


def record(
    rows: dict[str, Row],
    keys: dict[str, str],
    requested: list[str],
    crate: dict,
    deps: dict | None,
    has_dependents: bool,
    cut: bool,
    today: str,
) -> tuple[int, list[str]]:
    """Store one batch. Returns how many requested names finished, and the misses.

    ``deps`` is None when no dependent run started. ``cut`` means the
    deadline ended a run, so a missing line says nothing about the mutant.
    """
    def settle(row: Row, status: str) -> None:
        row.status, row.last_run, row.tries = status, today, 0

    def no_result(row: Row) -> None:
        row.tries += 1
        if row.tries >= STUCK_AFTER:
            row.status, row.last_run = "stuck", today

    closed = {"caught": "caught", "TIMEOUT": "caught", "unviable": "unviable"}
    wanted = set(requested)
    # The struct-field deletes --re does not filter. A miss waits for its own
    # turn, because the dependents did not run on it.
    for name, (kind, _line) in crate.items():
        if name not in wanted and name in keys and kind in closed:
            settle(rows[keys[name]], closed[kind])

    finished = 0
    misses: list[str] = []
    for name in requested:
        row = rows[keys[name]]
        kind, line = crate.get(name, ("", ""))
        if not kind:
            if not cut:
                no_result(row)
            continue
        finished += 1
        if kind == "UNRUN" and not carried(row, today):
            row.status, row.last_run = "unverified", today
            if not cut:
                no_result(row)
            continue
        if kind not in ("MISSED", "UNRUN"):
            settle(row, closed[kind])
            continue
        if has_dependents and carried(row, today):
            settle(row, "missed")
            misses.append(f"{line} (carried, dependents last ran {row.deps_at})")
            continue
        later, later_line = (deps or {}).get(name, ("", ""))
        if later == "caught":
            settle(row, "caught")
        elif later or not has_dependents:
            settle(row, "missed")
            row.deps_at = today if later else ""
            misses.append(later_line if later == "MISSED" else line)
        else:
            row.status, row.last_run = "unverified", today
            if deps is not None and not cut:
                no_result(row)
    return finished, misses


def catches(directory: Path) -> list[str]:
    """``name<TAB>failing tests`` for each mutant a cargo-mutants run caught."""
    report = directory / "outcomes.json"
    if not report.is_file():
        return []
    lines = []
    try:
        for outcome in json.loads(report.read_text())["outcomes"]:
            if outcome["summary"] != "CaughtMutant":
                continue
            log = (directory / outcome["log_path"]).read_text(errors="replace")
            tests = ", ".join(FAILED_TEST.findall(log)) or "no failing test in the log"
            lines.append(f"{outcome['scenario']['Mutant']['name']}\t{tests}")
    except (ValueError, LookupError, TypeError, OSError):
        # Cut off at the deadline, or another cargo-mutants wrote it. This
        # report explains a catch. It does not decide one.
        lines.append("unreadable outcomes.json")
    return lines


def health_report(rows: dict[str, Row], today: str) -> str:
    """Whether new code is being reached, and how long one full pass takes."""
    if not rows:
        return "No ledger."
    now = date.fromisoformat(today)

    def age(day: str) -> int:
        return (now - date.fromisoformat(day)).days

    by: dict[str, list[Row]] = {}
    for row in rows.values():
        by.setdefault(row.status, []).append(row)
    new = by.get("new", [])
    oldest = f", oldest {max(age(row.first_seen) for row in new)} days" if new else ""
    lines = [
        f"New: {len(new)} untested{oldest}.",
        f"Unverified: {len(by.get('unverified', []))}.",
        f"Missed: {len(by.get('missed', []))}.",
    ]
    recent = [row.last_run for row in rows.values() if row.last_run and age(row.last_run) < 7]
    if recent:
        nights = len(set(recent))
        pace = len(recent) / nights
        lines.append(
            f"Pace: {pace:.1f} mutants/night over {nights} night{'s' if nights > 1 else ''}."
            f" One full pass is about {len(rows) / pace:.1f} days."
        )
    else:
        lines.append("Pace: nothing tested in the last 7 days.")
    for row in by.get("stuck", []):
        lines.append(f"Stuck, no result {row.tries} runs in a row: {row.path}: {row.text}")
    return "\n".join(lines)


def _names(path: Path) -> list[str]:
    return load_mutants(path.read_text())


def _read_keys(path: Path) -> dict[str, str]:
    return dict(line.split("\t") for line in path.read_text().splitlines())


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser()
    sub = parser.add_subparsers(dest="cmd", required=True)

    def command(name: str, *paths: str) -> argparse.ArgumentParser:
        added = sub.add_parser(name)
        for flag in paths:
            added.add_argument(flag, type=Path, required=True)
        return added

    queue_p = command("queue", "--list", "--ledger", "--out-fresh", "--out-backlog", "--out-keys")
    queue_p.add_argument("--root", type=Path, default=Path("."))
    queue_p.add_argument("--diff", type=Path, help="recent changes, read only when there is no ledger")
    queue_p.add_argument("--today", required=True)

    due_p = command("due", "--ledger", "--keys", "--slice", "--phase1")
    due_p.add_argument("--pread", type=Path)
    due_p.add_argument("--today", required=True)

    rec_p = command("record", "--ledger", "--keys", "--slice", "--phase1", "--missed")
    rec_p.add_argument("--pread", type=Path)
    rec_p.add_argument("--phase2", type=Path)
    rec_p.add_argument("--has-dependents", action="store_true")
    rec_p.add_argument("--cut", action="store_true")
    rec_p.add_argument("--today", required=True)

    command("hide-unrequested", "--phase1", "--rerun", "--caught")
    command("catches", "--dir")
    command("health", "--ledger").add_argument("--today", required=True)

    batch_p = command("file-batch", "--queue")
    batch_p.add_argument("--offset", type=int, required=True)
    batch_p.add_argument("--cap", type=int, required=True)

    side_p = command("next-side")
    for flag in ("--elapsed", "--budget", "--fresh-left", "--backlog-left"):
        side_p.add_argument(flag, type=int, required=True)

    sched = command("schedule", "--fresh", "--backlog")
    for flag in ("--budget", "--batch-sec", "--cap"):
        sched.add_argument(flag, type=int, required=True)

    command("re").add_argument("line")
    command("package-for", "--metadata").add_argument("--path", required=True)
    command("dependents", "--metadata").add_argument("--package", required=True)
    command("dependent-timeout").add_argument("--seconds", type=int, required=True)

    args = parser.parse_args(argv)

    def crate_results() -> dict:
        pread = outcomes(args.pread.read_text()) if args.pread else None
        return with_pread(outcomes(args.phase1.read_text()), pread)

    if args.cmd == "queue":
        mutants = _names(args.list)
        if not mutants:
            # Syncing to it would drop every row.
            raise SystemExit(f"mutants_queue: no mutants in {args.list}")
        keys = mutant_keys(mutants, args.root)
        changed = changed_lines(args.diff.read_text()) if args.diff else set()
        rows = sync_ledger(read_ledger(args.ledger), keys, changed, args.today)
        fresh, backlog = build_queue(rows, keys)
        write_ledger(args.ledger, rows)
        args.out_fresh.write_text("".join(name + "\n" for name in fresh))
        args.out_backlog.write_text("".join(name + "\n" for name in backlog))
        args.out_keys.write_text("".join(f"{name}\t{key}\n" for name, key in keys.items()))
        print(len(fresh), len(backlog))
    elif args.cmd == "due":
        rows = read_ledger(args.ledger)
        for name in due_misses(
            rows, _read_keys(args.keys), _names(args.slice), crate_results(), args.today
        ):
            print(name)
    elif args.cmd == "record":
        rows = read_ledger(args.ledger)
        finished, misses = record(
            rows,
            _read_keys(args.keys),
            _names(args.slice),
            crate_results(),
            outcomes(args.phase2.read_text()) if args.phase2 else None,
            args.has_dependents,
            args.cut,
            args.today,
        )
        write_ledger(args.ledger, rows)
        with args.missed.open("a") as out:
            out.writelines(line + "\n" for line in misses)
        print(finished)
    elif args.cmd == "hide-unrequested":
        if args.caught.is_file():
            crate = outcomes(args.phase1.read_text())
            rerun = args.rerun.read_text().splitlines()
            args.caught.write_text(hide_unrequested(crate, rerun, args.caught.read_text()))
    elif args.cmd == "catches":
        for line in catches(args.dir):
            print(line)
    elif args.cmd == "health":
        print(health_report(read_ledger(args.ledger), args.today))
    elif args.cmd == "file-batch":
        for line in file_batch(args.queue.read_text().splitlines(), args.offset, args.cap):
            print(line)
    elif args.cmd == "next-side":
        print(next_side(args.elapsed, args.budget, args.fresh_left > 0, args.backlog_left > 0))
    elif args.cmd == "schedule":
        for side, start, name in schedule(
            args.fresh.read_text().splitlines(), args.backlog.read_text().splitlines(),
            args.budget, args.batch_sec, args.cap,
        ):
            print(f"{side}\t{start}\t{name}")
    elif args.cmd == "re":
        print(rust_re_exact(args.line))
    elif args.cmd == "package-for":
        print(package_for(json.loads(args.metadata.read_text()), args.path))
    elif args.cmd == "dependents":
        for name in dependents(json.loads(args.metadata.read_text()), args.package):
            print(name)
    elif args.cmd == "dependent-timeout":
        print(dependent_timeout(args.seconds))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
