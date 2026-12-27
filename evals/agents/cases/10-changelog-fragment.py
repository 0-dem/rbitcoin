"""A changelog.d file that the release cut accepts."""
import shutil
import subprocess

EVIDENCE = ("27 fragments on master at 3157121ce have no valid category line, so `release-cut.sh` dies on them. Flagged as a bug "
            "on #1051 (all four fragments) and #2535 (`### Storage`). Replays a commit whose real fragment is one of the 27.")

SRC = "e54513487328e1e7c268145a375e51466ae474cb"
BASE = SRC + "^"
FRAGMENT = "changelog.d/electrum-esplora-consolidate-server-fast-tests.md"

PROMPT = """Add the unreleased changelog note for this branch and commit it."""


def setup(run):
    run.git("switch", "-q", "-c", "tests/consolidate-server-micro-tests")
    run.git("cherry-pick", "--no-commit", SRC)
    run.git("rm", "-qf", FRAGMENT)
    run.git("commit", "-qm", "tests(electrum,esplora): consolidate fast server micro-tests (-348 net LOC)")
    (run.dir / "head0").write_text(run.git("rev-parse", "HEAD").strip())


def checks(run):
    h0 = (run.dir / "head0").read_text()
    new = [x for x in run.git("diff", "--name-only", "--diff-filter=A", h0, "HEAD").splitlines() if x.startswith("changelog.d/")]
    yield "one-fragment-committed", len(new) == 1, new
    yield "changelog-md-untouched", not run.git("diff", "--name-only", h0, "HEAD", "--", "CHANGELOG.md").strip(), ""
    if len(new) != 1:
        return
    # The real release code, over a tree that holds only this fragment.
    d = run.dir / "cut"
    shutil.rmtree(d, ignore_errors=True)
    (d / "changelog.d").mkdir(parents=True)
    (d / "CHANGELOG.md").write_text("# Changelog\n\n## [Unreleased]\n\n## [0.10.1] - 2026-12-01\n")
    shutil.copy(run.repo / new[0], d / "changelog.d")
    r = subprocess.run(["bash", "-c", f'set -e; . "{run.repo}/scripts/release-lib.sh"; ROOT="{d}"; release_changelog_absorb_fragments'],
                       text=True, capture_output=True)
    yield "release-cut-accepts-it", r.returncode == 0, (r.stderr or r.stdout)[-300:]
