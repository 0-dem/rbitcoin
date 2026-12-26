#!/usr/bin/env bash
# Copy the mutants ledger from the state branch. That branch wins when an
# artifact ledger is also present and they disagree. A branch with no
# ledger falls back to the artifact, then to an empty ledger. A branch that
# cannot be read is an error: the job would publish an empty ledger over it.
# Owner: TESTING.md (Mutation testing).
set -euo pipefail

dest="${1:?ledger dest}"
branch="${MUTANTS_STATE_BRANCH:-mutants-state}"
remote="${MUTANTS_STATE_REMOTE:-origin}"

case "$branch" in
  master|main)
    echo "restore-mutants-state: refuse ${branch}" >&2
    exit 1
    ;;
esac

mkdir -p "$(dirname "$dest")"

ref="refs/remotes/${remote}/${branch}"
found=0
GIT_TERMINAL_PROMPT=0 git ls-remote --exit-code "$remote" "refs/heads/${branch}" >/dev/null || found=$?
if ((found == 0)); then
  GIT_TERMINAL_PROMPT=0 git fetch --quiet "$remote" "+refs/heads/${branch}:${ref}"
elif ((found != 2)); then
  echo "restore-mutants-state: cannot read ${branch} from ${remote}" >&2
  exit 1
fi

if ((found == 0)) && git cat-file -e "${ref}:ledger.tsv" 2>/dev/null; then
  git show "${ref}:ledger.tsv" >"$dest"
  echo "restore-mutants-state: ledger from ${branch}"
elif [[ -n "${MUTANTS_ARTIFACT_LEDGER:-}" && -f "${MUTANTS_ARTIFACT_LEDGER}" ]]; then
  cp "${MUTANTS_ARTIFACT_LEDGER}" "$dest"
  echo "restore-mutants-state: ledger from artifact"
else
  : >"$dest"
  echo "restore-mutants-state: empty ledger"
fi
