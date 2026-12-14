#!/bin/bash
# Parallel landing gate with per-gate memoization.
# - All gates run concurrently as background jobs (Bazel gates serialize
#   naturally on Bazel's own server lock; C++ and python gates overlap).
# - NOT fail-fast: every gate runs to completion and all failures report at
#   once, with per-gate logs under .land-cache/.
# - Memoized: a gate that passed for this exact tree (git tree hash) is
#   skipped on retry, so a single red gate never costs a full re-run.
# Usage: tools/land.sh <branch> <pr-title-file> [extra-gate ...]
set -uo pipefail
repo_root="$(git rev-parse --show-toplevel)"
branch="$1"; body="$2"; shift 2
[[ -f "$body" ]] || { echo "land.sh: body file $body missing" >&2; exit 1; }
if ! git diff --quiet || ! git diff --cached --quiet; then
    echo "land.sh: dirty tree — commit or stash before landing" >&2; exit 1
fi
git fetch origin main
git merge origin/main --no-edit || { echo "land.sh: merge with origin/main failed" >&2; exit 1; }

tree=$(git rev-parse 'HEAD^{tree}')
cache=".land-cache/$tree"
mkdir -p "$cache"
echo "land.sh: gate cache $cache"

# Sources must be fresh before anything builds; cheap, always run.
make rust-sources-fresh || exit 1

# The -gate variants run each tool's unit tests AND the check it performs,
# reporting both. They replace the plain -check targets, which used to depend
# on their unit tests: a red suite stopped the check from running at all, so a
# real drift underneath stayed hidden until the tests were fixed.
gates=(cpp-probe
       pure-runtime-boundary-gate
       feature-compile-gate
       cargo-test-runtime cargo-test-scripting cargo-test-scripting-crate
       rust-runner-provenance-test
       scripted-golden-compare silver-corpus)
# Every performance landing remeasures the full ratchet three times and applies
# only lower baselines/ceilings. If it finds an improvement, the generated
# manifest delta is a required part of the landing rather than hidden slack.
timing_gates=(perf-gate-tighten)
for extra in "$@"; do gates+=("$extra"); done

run_gate() {
    local g="$1"
    if [[ -f "$cache/$g.ok" ]]; then
        echo "gate $g: cached pass"
        return 0
    fi
    local rc
    case "$g" in
        # The workspace run unifies tools (silver-corpus, rust-golden-runner)
        # and testing (nux-renderer) into nux-runtime; a bare -p build
        # skipped every test needing those seams, which rotted unseen.
        cargo-test-runtime)  "$repo_root/tools/bazel/runtime.py" test -p nux-runtime --features tools,testing > "$cache/$g.log" 2>&1; rc=$? ;;
        cargo-test-scripting) "$repo_root/tools/bazel/runtime.py" test -p nuxie --features scripting > "$cache/$g.log" 2>&1; rc=$? ;;

        # The gate above exercises the nuxie crate's scripting feature, not
        # the nux-scripting crate's own tests — those went red invisibly
        # twice (context_init_tests via 58a077bb, gpu_canvas_tools via PR
        # #236) before this gate existed.
        cargo-test-scripting-crate) "$repo_root/tools/bazel/runtime.py" test -p nux-scripting > "$cache/$g.log" 2>&1; rc=$? ;;
        *)                   make "$g" > "$cache/$g.log" 2>&1; rc=$? ;;
    esac
    if [[ $rc -eq 0 ]]; then
        touch "$cache/$g.ok"
        echo "gate $g: PASS"
    else
        echo "gate $g: FAIL (log: $cache/$g.log)"
    fi
    return $rc
}

# scripted-golden-compare and silver need cpp-probe's oracle; run probe first
# if not cached, everything else fully parallel.
if [[ ! -f "$cache/cpp-probe.ok" ]]; then
    run_gate cpp-probe || { echo "land.sh: cpp-probe failed — aborting (oracle prerequisite)"; exit 1; }
fi

pids=(); names=()
for g in "${gates[@]}"; do
    [[ "$g" == "cpp-probe" ]] && continue
    run_gate "$g" &
    pids+=($!); names+=("$g")
done
failed=()
for i in "${!pids[@]}"; do
    wait "${pids[$i]}" || failed+=("${names[$i]}")
done
if [[ ${#failed[@]} -gt 0 ]]; then
    echo "land.sh: FAILED gates: ${failed[*]}" >&2
    for g in "${failed[@]}"; do echo "--- $g (last 15 lines) ---"; tail -15 "$cache/$g.log"; done >&2
    exit 1
fi

# Timing gates run after the CPU-heavy parallel gates so their recorded ratios
# are not distorted by landing-time contention. Always publish the cached or
# fresh table on success.
for g in "${timing_gates[@]}"; do
    if ! run_gate "$g"; then
        echo "land.sh: FAILED gate: $g" >&2
        tail -15 "$cache/$g.log" >&2
        exit 1
    fi
    cat "$cache/$g.log"
done

if ! git diff --quiet -- perf-corpus.toml; then
    echo "land.sh: perf ratios improved — commit the tightened perf-corpus.toml and rerun the lane" >&2
    git diff -- perf-corpus.toml >&2
    exit 1
fi

git push -u origin "$branch" || exit 1
# A prior land.sh run may have created the PR and then lost the merge race with
# main advancing; reuse the branch's open PR instead of aborting the retry.
if ! gh pr create --base main --head "$branch" --title "$(head -1 "$body")" --body "$(tail -n +2 "$body")"; then
    existing=$(gh pr list --head "$branch" --state open --json number --jq '.[0].number')
    if [[ -z "$existing" ]]; then
        echo "land.sh: gh pr create failed and no open PR exists for $branch" >&2; exit 1
    fi
    echo "land.sh: reusing existing open PR #$existing for $branch"
fi
# Repo ruleset (2026-08-06): merge commits disallowed; a "Required signoffs"
# status check gates the merge and admin does not bypass it. Rebase-merge
# needs a linear branch, so landings that merged origin/main must rebase
# before invoking land.sh. Queue the merge and report instead of failing.
if gh pr merge --rebase 2>/tmp/land-merge-err.txt; then
    echo "LANDED: $branch"
elif grep -q "Required signoffs" /tmp/land-merge-err.txt; then
    gh pr merge --rebase --auto >/dev/null 2>&1 || true
    echo "GATES GREEN, AWAITING SIGNOFF: $branch (auto-merge queued; approve the Required signoffs check to land)"
else
    cat /tmp/land-merge-err.txt >&2
    echo "land.sh: merge failed for $branch" >&2; exit 1
fi
