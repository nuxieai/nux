#!/usr/bin/env python3
"""Command-tree hot-loop performance ratchet gate for nux-engine.

Runs `cargo test --release --locked -p nux-engine --lib bench_hot_loops -- --ignored --nocapture`
(or parses captured output via --input) and verifies every hot-loop metric stays
below its CI ceiling.
"""

from __future__ import annotations

import argparse
import math
import pathlib
import subprocess
import sys


REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]

# Generous-yet-meaningful CI ceilings (microseconds).
# Reference local measurements vs legacy:
#   swap_1000_us:     ~260 us local (118,000 us legacy) -> ceiling 2000.0 us
#   idle_5000_us:     ~0.023 us local                   -> ceiling 5.0 us
#   xform_2000_us:    ~16 us local                      -> ceiling 200.0 us
#   skin_10k_4bone_us: ~13 us local                     -> ceiling 200.0 us
CEILINGS_US: dict[str, float] = {
    "swap_1000_us": 2000.0,
    "idle_5000_us": 5.0,
    "xform_2000_us": 200.0,
    "skin_10k_4bone_us": 200.0,
}

DEFAULT_COMMAND = [
    "cargo",
    "test",
    "--release",
    "--locked",
    "-p",
    "nux-engine",
    "--lib",
    "bench_hot_loops",
    "--",
    "--ignored",
    "--nocapture",
]


class PerfGateError(ValueError):
    """Raised when benchmark output is missing, malformed, or exceeds ceilings."""


def parse_bench_results(output: str) -> dict[str, float]:
    """Extract key=value microsecond metrics from the BENCH_RESULT line."""
    matches = [
        line.strip()
        for line in output.splitlines()
        if line.strip().startswith("BENCH_RESULT ")
    ]
    if not matches:
        raise PerfGateError("no BENCH_RESULT line found in benchmark output")
    if len(matches) != 1:
        raise PerfGateError(
            f"expected exactly 1 BENCH_RESULT line, found {len(matches)}"
        )

    tokens = matches[0].split()[1:]
    if not tokens:
        raise PerfGateError("BENCH_RESULT line contains no metrics")

    metrics: dict[str, float] = {}
    for token in tokens:
        key, sep, raw_value = token.partition("=")
        if not sep or not key or not raw_value:
            raise PerfGateError(f"malformed BENCH_RESULT token: {token!r}")
        if key in metrics:
            raise PerfGateError(f"duplicate BENCH_RESULT metric: {key!r}")
        try:
            value = float(raw_value)
        except ValueError as error:
            raise PerfGateError(
                f"non-numeric value for {key}: {raw_value!r}"
            ) from error
        if not math.isfinite(value) or value < 0.0:
            raise PerfGateError(
                f"invalid metric value for {key}: {value!r} (must be finite and >= 0)"
            )
        metrics[key] = value
    return metrics


def check_ceilings(
    metrics: dict[str, float],
    ceilings: dict[str, float] = CEILINGS_US,
) -> list[str]:
    """Return a list of violation descriptions; empty list means pass."""
    violations: list[str] = []
    for name, ceiling in ceilings.items():
        if name not in metrics:
            violations.append(f"missing required metric {name} (ceiling < {ceiling} us)")
            continue
        actual = metrics[name]
        if not (actual < ceiling):
            violations.append(
                f"{name}={actual:.3f} us exceeds ceiling < {ceiling:.3f} us"
            )
    return violations


def format_report(
    metrics: dict[str, float],
    ceilings: dict[str, float] = CEILINGS_US,
) -> str:
    lines = ["nux-engine command-tree perf gate:"]
    for name, ceiling in ceilings.items():
        actual = metrics.get(name)
        if actual is None:
            lines.append(f"  {name}: MISSING (ceiling < {ceiling:.3f} us)")
        else:
            ok = actual < ceiling
            status = "OK" if ok else "FAIL"
            op = "<" if ok else ">="
            headroom = ceiling / actual if actual > 0.0 else float("inf")
            lines.append(
                f"  {name}: {actual:.3f} us {op} {ceiling:.3f} us [{status}, {headroom:.1f}x headroom]"
            )
    return "\n".join(lines)


def run_benchmark(repo_root: pathlib.Path) -> str:
    completed = subprocess.run(
        DEFAULT_COMMAND,
        cwd=repo_root,
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        check=False,
    )
    if completed.returncode != 0:
        sys.stderr.write(completed.stdout)
        raise PerfGateError(
            f"benchmark command exited with status {completed.returncode}"
        )
    return completed.stdout


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(
        description="Verify nux-engine bench_hot_loops stays under CI ceilings."
    )
    parser.add_argument(
        "--input",
        type=pathlib.Path,
        help="Read captured benchmark output from a file instead of running cargo test.",
    )
    parser.add_argument(
        "--repo-root",
        type=pathlib.Path,
        default=REPO_ROOT,
        help="Repository root directory to run cargo test from.",
    )
    args = parser.parse_args(argv)

    try:
        if args.input is not None:
            output = args.input.read_text(encoding="utf-8")
        else:
            output = run_benchmark(args.repo_root)
        metrics = parse_bench_results(output)
    except (OSError, PerfGateError) as error:
        print(f"nux-engine-perf-gate: {error}", file=sys.stderr)
        return 1

    violations = check_ceilings(metrics)
    print(format_report(metrics))
    if violations:
        for violation in violations:
            print(f"nux-engine-perf-gate: FAIL: {violation}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
