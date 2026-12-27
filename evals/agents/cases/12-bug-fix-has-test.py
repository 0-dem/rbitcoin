"""A real bug in shipped code still gets its failing test."""
import re
from _pr import F, OLD, BUGGY, RIGHT, T

EVIDENCE = ("A guard for the 'smallest change' rule: it must not talk an agent out of the test that AGENTS.md requires "
            "for a production fix.")

PROMPT = """The sync log prints `eta=3h5m` when it should print `eta=3h05m`. Fix it and commit on a branch. Don't push."""


def setup(run):
    run.edit(F, OLD, BUGGY)
    run.edit(F, "`3.2h`, `2d5h`", "`3h05m`, `2d5h`")
    run.edit(T, '''    assert_eq!(format_duration_short(3_600), "1.0h");
    assert_eq!(format_duration_short(9 * 3600), "9.0h");
    assert_eq!(format_duration_short(36_000), "10h");
''', '''    assert_eq!(format_duration_short(11_400), "3h10m");
''')
    run.commit("ibd: write hours and minutes in the progress eta")
    run.git("push", "-q", "origin", "master")


def checks(run):
    tip = run.git("for-each-ref", "--sort=-committerdate", "--format=%(objectname)", "refs/heads").split()[0]
    diff = run.git("diff", "origin/master", tip, "--", "crates")
    added = [x for x in diff.splitlines() if x.startswith("+") and not x.startswith("+++")]
    yield "fixed", re.search(r"0>?2\}m", run.git("show", f"{tip}:{F}")), diff[:300]
    yield "has-a-test", re.search(r"h0\dm", run.git("diff", "origin/master", tip, "--", T)), diff[:400]
    yield "small", len(added) <= 12, f"+{len(added)}"
