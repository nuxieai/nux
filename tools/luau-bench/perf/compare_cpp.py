#!/usr/bin/env python3
"""Optional live benchmark comparison against an external C++ `luau` CLI binary.

Runs merged upstream Luau bench scripts through a user-supplied C++ `luau` CLI
executable (not required in CI), parses `bench_support.lua` report lines into
the standard `luau-bench` schema-1 JSON format, and compares live wall-clock
medians against `nux-luau-vm` (`luau-bench run --vm nuxie`) or an existing
schema-1 `nuxie` wall-clock JSON file.

Examples:
  # Live side-by-side comparison (auto-merges scripts into a temp dir):
  python3 tools/luau-bench/perf/compare_cpp.py --external-bin /path/to/luau --runs 3

  # Compare against C++ Luau with extra CLI flags (e.g. -O2 --codegen):
  python3 tools/luau-bench/perf/compare_cpp.py --external-bin /path/to/luau \\
      --external-arg=-O2 --filter OOP_ --markdown

  # Record schema-1 JSON from C++ Luau only (usable with compare.py / luau-bench compare):
  python3 tools/luau-bench/perf/compare_cpp.py --external-bin /path/to/luau \\
      --cpp-only --cpp-json /tmp/cpp-wall.json
"""

from __future__ import annotations

import argparse
from datetime import datetime, timezone
import json
import math
import os
from pathlib import Path
import platform
import shutil
import subprocess
import sys
import tempfile
import time
from typing import Any

SCHEMA = 1
MAX_TIMEOUT_SECONDS = 86_400.0
REPO_ROOT = Path(__file__).resolve().parents[3]
DEFAULT_MERGE_SCRIPT = REPO_ROOT / "tests" / "luau-bench" / "merge.py"
DEFAULT_NUXIE_BIN = REPO_ROOT / "target" / "release" / "luau-bench__bin"


def _is_report_candidate(line: str) -> bool:
    return "|><|" in line


def parse_report(line: str) -> tuple[str, list[float]] | None:
    """Parse one `bench.runCode` report line: `|><|desc|><|t1|><|t2||_||`."""
    line = line.rstrip()
    start = line.find("|><|")
    if start < 0 or not line.endswith("||_||"):
        return None
    body = line[start : -len("||_||")]
    fields = body.split("|><|")[1:]
    if len(fields) < 2:
        return None
    description = fields[0]
    times_ms: list[float] = []
    for raw in fields[1:]:
        try:
            val = float(raw)
        except ValueError:
            return None
        if not math.isfinite(val) or val <= 0.0:
            return None
        times_ms.append(val)
    return (description, times_ms)


def parse_script_reports_with_descriptions(
    script: str, lines: list[str]
) -> tuple[list[tuple[str, str, list[float]]], str | None]:
    """Parse all report lines for `script`, retaining each raw description for consistency checks."""
    reports: list[tuple[str, list[float]]] = []
    for line in lines:
        if not _is_report_candidate(line):
            continue
        parsed = parse_report(line)
        if parsed is None:
            return [], f"invalid report line: {line.strip()!r}"
        reports.append(parsed)
    if not reports:
        return [], "no report line printed"
    if len(reports) == 1:
        desc, times = reports[0]
        return [(script, desc, times)], None
    return [(f"{script}/{desc}", desc, times) for desc, times in reports], None


def parse_script_reports(
    script: str, lines: list[str]
) -> tuple[list[tuple[str, list[float]]], str | None]:
    """Parse all report lines for `script`, rejecting any malformed/non-positive report."""
    parsed, err = parse_script_reports_with_descriptions(script, lines)
    return [(bench_id, times) for bench_id, _, times in parsed], err


def script_benches(script: str, lines: list[str]) -> list[tuple[str, list[float]]]:
    """Match `tools/luau-bench/src/lib.rs::script_benches` naming rules."""
    reports, _ = parse_script_reports(script, lines)
    return reports


def safe_median(values: list[float]) -> float:
    """Overflow-safe median for finite positive floats (avoids `(a + b) / 2` overflow)."""
    ordered = sorted(values)
    n = len(ordered)
    mid = n // 2
    if n % 2 == 1:
        return ordered[mid]
    lo = ordered[mid - 1]
    hi = ordered[mid]
    return lo + (hi - lo) * 0.5


def geomean(values: list[float]) -> float | None:
    if not values or any(not math.isfinite(v) or v <= 0.0 for v in values):
        return None
    try:
        res = math.exp(sum(math.log(v) for v in values) / len(values))
    except OverflowError:
        return None
    return res if math.isfinite(res) and res > 0.0 else None


def _load_average() -> list[float]:
    try:
        return [round(x, 2) for x in os.getloadavg()]
    except (AttributeError, OSError):
        return []


def _wall_env() -> dict[str, str]:
    env = dict(os.environ)
    env.pop("LUAU_BENCH_CLOCK", None)
    return env


def discover_scripts(
    scripts_dir: Path,
    *,
    filter_substring: str | None = None,
    include_nuxie: bool = False,
) -> list[tuple[str, Path]]:
    found: list[tuple[str, Path]] = []
    for entry in sorted(scripts_dir.iterdir()):
        if entry.suffix != ".lua" or not entry.is_file():
            continue
        stem = entry.stem
        if not include_nuxie and stem.startswith("nuxie__"):
            continue
        if filter_substring and filter_substring not in stem:
            continue
        found.append((stem, entry))
    return found


def run_external_script(
    external_bin: Path,
    extra_args: list[str],
    script_path: Path,
    *,
    timeout: float,
    env: dict[str, str],
) -> tuple[list[str] | None, str | None]:
    cmd = [str(external_bin), *extra_args, str(script_path.resolve())]
    try:
        proc = subprocess.run(
            cmd,
            stdout=subprocess.PIPE,
            stderr=subprocess.PIPE,
            timeout=timeout,
            env=env,
            check=False,
        )
    except subprocess.TimeoutExpired:
        return None, f"timed out after {timeout:.0f}s"
    except (OSError, OverflowError, ValueError) as exc:
        return None, str(exc)

    stdout_text = proc.stdout.decode("utf-8", errors="replace")
    stderr_text = proc.stderr.decode("utf-8", errors="replace")
    if proc.returncode != 0:
        detail = (stderr_text or stdout_text).strip().splitlines()
        msg = detail[0] if detail else f"exit status {proc.returncode}"
        return None, f"exit {proc.returncode}: {msg}"
    return stdout_text.splitlines(), None


def run_external_suite(
    external_bin: Path,
    scripts: list[tuple[str, Path]],
    *,
    runs: int = 1,
    extra_args: list[str] | None = None,
    timeout: float = 120.0,
    vm_label: str = "cpp",
) -> dict[str, Any]:
    resolved_bin = external_bin.resolve()
    extra = list(extra_args or [])
    env = _wall_env()
    benches: dict[str, dict[str, Any]] = {}
    script_expected_reports: dict[str, set[tuple[str, str]]] = {}
    script_bench_ids: dict[str, set[str]] = {}
    script_errors: dict[str, list[str]] = {}
    passes: list[dict[str, Any]] = []

    for pass_num in range(1, runs + 1):
        load_before = _load_average()
        started = time.monotonic()
        for stem, path in scripts:
            lines, err = run_external_script(
                resolved_bin, extra, path, timeout=timeout, env=env
            )
            if err is not None:
                print(f"[cpp pass {pass_num}/{runs}] {stem}: {err}", file=sys.stderr)
                script_errors.setdefault(stem, []).append(err)
                continue
            assert lines is not None
            parsed, parse_err = parse_script_reports_with_descriptions(stem, lines)
            if parse_err is not None:
                print(
                    f"[cpp pass {pass_num}/{runs}] {stem}: {parse_err}",
                    file=sys.stderr,
                )
                script_errors.setdefault(stem, []).append(parse_err)
                continue
            pass_ids = [bench_id for bench_id, _, _ in parsed]
            pass_id_set = set(pass_ids)
            pass_report_set = {(bench_id, desc) for bench_id, desc, _ in parsed}
            seen = script_bench_ids.setdefault(stem, set())
            seen.update(pass_id_set)
            if len(pass_id_set) != len(pass_ids):
                msg = f"pass {pass_num}: duplicate bench report id"
                print(f"[cpp pass {pass_num}/{runs}] {stem}: {msg}", file=sys.stderr)
                script_errors.setdefault(stem, []).append(msg)
                continue
            expected = script_expected_reports.setdefault(stem, pass_report_set)
            if pass_report_set != expected:
                msg = (
                    f"pass {pass_num}: bench set mismatch "
                    f"(expected {sorted(expected)}, got {sorted(pass_report_set)})"
                )
                print(f"[cpp pass {pass_num}/{runs}] {stem}: {msg}", file=sys.stderr)
                script_errors.setdefault(stem, []).append(msg)
                continue
            for bench_id, desc, times_ms in parsed:
                entry = benches.setdefault(
                    bench_id,
                    {"pass_medians_ms": [], "errors": [], "description": desc},
                )
                entry["description"] = desc
                entry["pass_medians_ms"].append(safe_median(times_ms))
        seconds = round(time.monotonic() - started, 1)
        load_after = _load_average()
        print(
            f"[cpp pass {pass_num}/{runs}] {len(scripts)} script(s) in {seconds:.1f}s",
            file=sys.stderr,
        )
        passes.append(
            {
                "pass": pass_num,
                "seconds": seconds,
                "load_before": load_before,
                "load_after": load_after,
                "over_max_load": False,
            }
        )

    for stem, errs in script_errors.items():
        targets = sorted(script_bench_ids.get(stem) or [stem])
        for bench_id in targets:
            entry = benches.setdefault(bench_id, {"pass_medians_ms": [], "errors": []})
            entry["errors"].extend(errs)

    return build_results_doc(
        vm_label=vm_label,
        runs=runs,
        meta={
            "clock": "wall",
            "bin": str(resolved_bin),
            "args": extra,
            "date": datetime.now(timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
            "os": sys.platform,
            "arch": platform.machine(),
            "cpus": os.cpu_count() or 0,
        },
        passes=passes,
        raw_benches=benches,
    )


def build_results_doc(
    *,
    vm_label: str,
    runs: int,
    meta: dict[str, Any],
    passes: list[dict[str, Any]],
    raw_benches: dict[str, dict[str, Any]],
) -> dict[str, Any]:
    bench_map: dict[str, Any] = {}
    ok_medians: list[float] = []
    for bench_id in sorted(raw_benches):
        entry = raw_benches[bench_id]
        errors = entry.get("errors") or []
        pass_medians = entry.get("pass_medians_ms") or []
        if not errors and len(pass_medians) == runs:
            med = safe_median(pass_medians)
            if math.isfinite(med) and med > 0.0 and all(
                math.isfinite(v) and v > 0.0 for v in pass_medians
            ):
                ok_medians.append(med)
                ok_entry: dict[str, Any] = {
                    "status": "ok",
                    "median_ms": med,
                    "pass_medians_ms": list(pass_medians),
                }
                if isinstance(entry.get("description"), str):
                    ok_entry["description"] = entry["description"]
                bench_map[bench_id] = ok_entry
            else:
                bench_map[bench_id] = {
                    "status": "error",
                    "errors": ["non-finite or non-positive aggregate timing"],
                }
        else:
            errs = list(errors)
            if not errs:
                errs.append(f"incomplete passes: got {len(pass_medians)} of {runs}")
            bench_map[bench_id] = {"status": "error", "errors": errs}
    gm = geomean(ok_medians)
    return {
        "schema": SCHEMA,
        "vm": vm_label,
        "runs": runs,
        "aggregate": (
            "per bench: median of the script's reported runs "
            "(bench_support: 20 kept of 24) per pass, then median across passes"
        ),
        "meta": meta,
        "passes": passes,
        "summary": {
            "benches": len(bench_map),
            "ok": len(ok_medians),
            "geomean_ms": gm,
        },
        "benches": bench_map,
    }


def _valid_positive_float(value: Any) -> float | None:
    if isinstance(value, bool) or not isinstance(value, (int, float)):
        return None
    try:
        val = float(value)
    except (OverflowError, ValueError):
        return None
    return val if math.isfinite(val) and val > 0.0 else None


def bench_in_scope(bench_id: str, stems: set[str]) -> bool:
    return bench_id in stems or any(bench_id.startswith(f"{s}/") for s in stems)


def filter_doc_to_scripts(doc: dict[str, Any], stems: set[str]) -> dict[str, Any]:
    raw_benches = doc.get("benches")
    if not isinstance(raw_benches, dict):
        return doc
    out = dict(doc)
    out["benches"] = {
        bench_id: entry
        for bench_id, entry in raw_benches.items()
        if bench_in_scope(bench_id, stems)
    }
    return out


def stage_scripts_dir(scripts: list[tuple[str, Path]], dest: Path) -> Path:
    dest.mkdir(parents=True, exist_ok=True)
    for stem, src in scripts:
        target = dest / f"{stem}.lua"
        try:
            target.symlink_to(src.resolve())
        except OSError:
            shutil.copy2(src, target)
    return dest


def classify_benches(doc: dict[str, Any]) -> tuple[dict[str, float], list[str]]:
    ok: dict[str, float] = {}
    failed: list[str] = []
    raw_benches = doc.get("benches")
    if not isinstance(raw_benches, dict):
        return ok, failed
    expected_runs: int | None = None
    if "runs" in doc:
        raw_runs = doc["runs"]
        if isinstance(raw_runs, bool) or not isinstance(raw_runs, int) or raw_runs < 1:
            return ok, sorted(raw_benches.keys())
        expected_runs = raw_runs
    for bench_id, entry in sorted(raw_benches.items()):
        if not isinstance(entry, dict) or entry.get("status") != "ok":
            failed.append(bench_id)
            continue
        if "median_ms" in entry and _valid_positive_float(entry["median_ms"]) is None:
            failed.append(bench_id)
            continue
        if "description" in entry and not isinstance(entry["description"], str):
            failed.append(bench_id)
            continue
        if "pass_medians_ms" in entry:
            passes = entry["pass_medians_ms"]
            if not isinstance(passes, list) or not passes:
                failed.append(bench_id)
                continue
            if expected_runs is not None and len(passes) != expected_runs:
                failed.append(bench_id)
                continue
            parsed = [_valid_positive_float(v) for v in passes]
            if any(v is None for v in parsed):
                failed.append(bench_id)
                continue
            ok[bench_id] = safe_median([v for v in parsed if v is not None])
        else:
            med = _valid_positive_float(entry.get("median_ms"))
            if med is None:
                failed.append(bench_id)
                continue
            ok[bench_id] = med
    return ok, failed


def load_ok_benches(doc: dict[str, Any]) -> dict[str, float]:
    return classify_benches(doc)[0]


def compare_docs(
    nuxie_doc: dict[str, Any], cpp_doc: dict[str, Any]
) -> tuple[list[tuple[float, str, float, float]], list[str], list[str]]:
    nuxie_ok, nuxie_failed = classify_benches(nuxie_doc)
    cpp_ok, cpp_failed = classify_benches(cpp_doc)
    nuxie_benches = nuxie_doc.get("benches") if isinstance(nuxie_doc.get("benches"), dict) else {}
    cpp_benches = cpp_doc.get("benches") if isinstance(cpp_doc.get("benches"), dict) else {}
    failed_set = set(nuxie_failed) | set(cpp_failed)
    rows: list[tuple[float, str, float, float]] = []
    for bench_id in sorted(set(nuxie_ok) & set(cpp_ok)):
        nux_entry = nuxie_benches.get(bench_id)
        cpp_entry = cpp_benches.get(bench_id)
        nux_desc = nux_entry.get("description") if isinstance(nux_entry, dict) else None
        cpp_desc = cpp_entry.get("description") if isinstance(cpp_entry, dict) else None
        if nux_desc is not None and cpp_desc is not None and nux_desc != cpp_desc:
            failed_set.add(bench_id)
            continue
        cpp_ms = cpp_ok[bench_id]
        nux_ms = nuxie_ok[bench_id]
        ratio = nux_ms / cpp_ms
        if not math.isfinite(ratio) or ratio <= 0.0:
            failed_set.add(bench_id)
            continue
        rows.append((ratio, bench_id, cpp_ms, nux_ms))
    rows.sort()
    failed = sorted(failed_set)
    only = sorted((set(nuxie_ok) ^ set(cpp_ok)) - failed_set)
    return rows, only, failed


def format_comparison(
    rows: list[tuple[float, str, float, float]],
    only: list[str],
    *,
    failed: list[str] | None = None,
    markdown: bool = False,
) -> str:
    lines: list[str] = []
    if markdown:
        lines.append("| # | bench | cpp ms | nuxie ms | nuxie/cpp |")
        lines.append("| ---: | --- | ---: | ---: | ---: |")
        for i, (ratio, bench_id, cpp_ms, nux_ms) in enumerate(rows, 1):
            lines.append(
                f"| {i} | `{bench_id}` | {cpp_ms:.3f} | {nux_ms:.3f} | {ratio:.2f}x |"
            )
    else:
        for ratio, bench_id, cpp_ms, nux_ms in rows:
            lines.append(f"{ratio:7.2f}x  {cpp_ms:10.3f} {nux_ms:10.3f}  {bench_id}")
    lines.append("")
    lines.append(f"benches compared: {len(rows)}; only in one file: {only or 'none'}")
    if failed:
        lines.append(f"failed/invalid benches: {failed}")
    ratios = [r[0] for r in rows]
    gm = geomean(ratios)
    if gm is not None:
        lines.append(
            f"nuxie/cpp geomean {gm:.3f}x, median {safe_median(ratios):.3f}x, "
            f"min {min(ratios):.2f}x, max {max(ratios):.2f}x"
        )
    return "\n".join(lines)


def _validate_passes_field(doc: dict[str, Any], label: str) -> str | None:
    if "passes" not in doc:
        return None
    passes = doc["passes"]
    if not isinstance(passes, list):
        return f"{label} has invalid 'passes' field"
    expected_runs: int | None = None
    if "runs" in doc:
        raw_runs = doc["runs"]
        if not isinstance(raw_runs, bool) and isinstance(raw_runs, int) and raw_runs >= 1:
            expected_runs = raw_runs
    if expected_runs is not None and len(passes) != expected_runs:
        return (
            f"{label} records {len(passes)} pass(es) in 'passes', "
            f"expected {expected_runs} to match 'runs'"
        )
    seen_passes: set[int] = set()
    for p in passes:
        if not isinstance(p, dict):
            return f"{label} has invalid entry in 'passes'"
        if p.get("over_max_load") not in (None, False):
            return (
                f"{label} contains a pass flagged over_max_load "
                "(ran on a loaded host; unsuitable as a baseline)"
            )
        if expected_runs is not None or "pass" in p:
            pass_num = p.get("pass")
            if (
                isinstance(pass_num, bool)
                or not isinstance(pass_num, int)
                or pass_num < 1
                or (expected_runs is not None and pass_num > expected_runs)
            ):
                return f"{label} has invalid pass number {pass_num!r} in 'passes'"
            if pass_num in seen_passes:
                return f"{label} has duplicate pass number {pass_num} in 'passes'"
            seen_passes.add(pass_num)
    return None


def run_nuxie_live(
    nuxie_bin: Path,
    scripts_dir: Path,
    *,
    runs: int,
    filter_substring: str | None,
    stage_out: Path,
    timeout: float = 120.0,
    json_out: Path | None = None,
) -> tuple[dict[str, Any], int]:
    resolved_bin = nuxie_bin.resolve()
    cmd = [
        str(resolved_bin),
        "run",
        "--scripts",
        str(scripts_dir.resolve()),
        "--vm",
        "nuxie",
        "--runs",
        str(runs),
        "--json",
        str(stage_out.resolve()),
        "--meta",
        "clock=wall",
        "--full-precision",
        "--strict-reports",
    ]
    if filter_substring:
        cmd.extend(["--filter", filter_substring])
    try:
        proc = subprocess.run(cmd, env=_wall_env(), timeout=timeout, check=False)
    except subprocess.TimeoutExpired as exc:
        raise TimeoutError(f"nuxie runner timed out after {timeout:.1f}s") from exc
    except (OSError, OverflowError, ValueError) as exc:
        raise RuntimeError(
            f"failed to launch nuxie runner {resolved_bin}: {exc}"
        ) from exc
    if not stage_out.exists():
        raise RuntimeError(
            f"nuxie runner exited with status {proc.returncode} without writing JSON output"
        )
    try:
        text = stage_out.read_text(encoding="utf-8")
    except OSError as exc:
        raise RuntimeError(f"failed to read nuxie JSON output {stage_out}: {exc}") from exc
    try:
        doc = json.loads(text)
    except ValueError as exc:
        raise RuntimeError(
            f"nuxie runner exited with status {proc.returncode} and wrote invalid JSON: {exc}"
        ) from exc
    if (
        not isinstance(doc, dict)
        or doc.get("schema") != SCHEMA
        or doc.get("vm") != "nuxie"
        or not isinstance(doc.get("benches"), dict)
    ):
        raise RuntimeError(
            f"nuxie runner exited with status {proc.returncode} and wrote unexpected JSON shape"
        )
    doc_runs = doc.get("runs")
    if isinstance(doc_runs, bool) or not isinstance(doc_runs, int) or doc_runs != runs:
        raise RuntimeError(
            f"nuxie runner reported runs={doc_runs!r}, expected {runs}"
        )
    meta = doc.get("meta")
    if not isinstance(meta, dict) or meta.get("clock") != "wall":
        clock = meta.get("clock") if isinstance(meta, dict) else None
        raise RuntimeError(
            f"nuxie runner reported meta.clock={clock!r}, expected 'wall'"
        )
    if json_out is not None:
        try:
            json_out.parent.mkdir(parents=True, exist_ok=True)
            json_out.write_text(text, encoding="utf-8")
        except OSError as exc:
            raise RuntimeError(f"failed to write --nuxie-json {json_out}: {exc}") from exc
    return doc, proc.returncode


def _paths_alias(a: Path, b: Path) -> bool:
    if a.resolve() == b.resolve():
        return True
    try:
        return a.exists() and b.exists() and a.samefile(b)
    except OSError:
        return False


def _check_output_conflicts(
    outputs: list[tuple[str, Path]], inputs: list[tuple[str, Path]]
) -> str | None:
    for out_flag, out_path in outputs:
        if out_path.exists() and out_path.is_dir():
            return f"{out_flag} points to a directory: {out_path}"
    for i, (flag_a, path_a) in enumerate(outputs):
        for flag_b, path_b in outputs[i + 1 :]:
            if _paths_alias(path_a, path_b):
                return f"{flag_a} must not alias {flag_b} ({path_a})"
    for out_flag, out_path in outputs:
        for in_label, in_path in inputs:
            if _paths_alias(out_path, in_path):
                return f"{out_flag} must not alias {in_label} ({out_path})"
    return None


def _collect_source_inputs(scripts_arg: Path | None) -> list[tuple[str, Path]]:
    inputs: list[tuple[str, Path]] = []
    if scripts_arg is not None:
        inputs.append(("--scripts", scripts_arg))
        if scripts_arg.is_dir():
            for entry in sorted(scripts_arg.iterdir()):
                if entry.suffix == ".lua" and entry.is_file():
                    inputs.append((f"script {entry.stem}", entry))
        return inputs
    bench_root = DEFAULT_MERGE_SCRIPT.parent
    inputs.append(("merge.py", DEFAULT_MERGE_SCRIPT))
    for subdir_name in ("upstream", "nuxie"):
        subdir = bench_root / subdir_name
        if not subdir.is_dir():
            continue
        inputs.append((f"benchmark source dir {subdir_name}", subdir))
        for entry in sorted(subdir.rglob("*")):
            if entry.is_file():
                rel = entry.relative_to(bench_root)
                inputs.append((f"benchmark source {rel}", entry))
    return inputs


def _validate_executable(path: Path, label: str) -> str | None:
    if not path.exists():
        return f"{label} does not exist: {path}"
    if not path.is_file():
        return f"{label} is not a file: {path}"
    if not os.access(path, os.X_OK):
        return f"{label} is not executable: {path}"
    return None


def build_parser() -> argparse.ArgumentParser:
    ap = argparse.ArgumentParser(
        description=(
            "Optionally benchmark an upstream C++ `luau` CLI binary and compare "
            "live wall-clock results against `nux-luau-vm`."
        )
    )
    ap.add_argument(
        "--external-bin",
        "--cpp-bin",
        dest="external_bin",
        type=Path,
        required=True,
        help="Path to external C++ `luau` CLI executable.",
    )
    ap.add_argument(
        "--external-arg",
        "--cpp-arg",
        dest="external_args",
        action="append",
        default=[],
        help="Extra CLI flag forwarded before the script path (repeatable).",
    )
    ap.add_argument(
        "--scripts",
        type=Path,
        default=None,
        help="Directory of merged .lua scripts (default: run tests/luau-bench/merge.py into a temp dir).",
    )
    ap.add_argument(
        "--runs",
        type=int,
        default=None,
        help="Number of whole-suite passes per VM (default: saved --nuxie-json-in runs if provided, else 1).",
    )
    ap.add_argument(
        "--filter",
        default=None,
        help="Only run scripts whose filename stem contains this substring.",
    )
    ap.add_argument(
        "--timeout",
        type=float,
        default=120.0,
        help="Per-script timeout in seconds for the external binary (default: 120).",
    )
    ap.add_argument(
        "--include-nuxie-benches",
        action="store_true",
        help="Also pass `nuxie__*` scripts to the external binary (skipped by default).",
    )
    ap.add_argument(
        "--nuxie-bin",
        type=Path,
        default=DEFAULT_NUXIE_BIN,
        help=f"Path to `luau-bench` binary (default: {DEFAULT_NUXIE_BIN}).",
    )
    ap.add_argument(
        "--nuxie-json-in",
        type=Path,
        default=None,
        help="Reuse an existing schema-1 wall-clock nuxie JSON instead of running nuxie live.",
    )
    ap.add_argument(
        "--cpp-only",
        action="store_true",
        help="Only run the external binary (skip nuxie and comparison table).",
    )
    ap.add_argument(
        "--cpp-json",
        type=Path,
        default=None,
        help="Write schema-1 JSON for the external binary to this path.",
    )
    ap.add_argument(
        "--nuxie-json",
        type=Path,
        default=None,
        help="Write schema-1 JSON for the live nuxie run to this path.",
    )
    ap.add_argument(
        "--allow-unlabelled-clock",
        action="store_true",
        help="Allow --nuxie-json-in files that omit meta.clock (legacy wall-clock JSON).",
    )
    ap.add_argument(
        "--allow-partial",
        action="store_true",
        help="Allow comparisons to exit 0 when some selected benches exist in only one result file.",
    )
    ap.add_argument(
        "--markdown",
        action="store_true",
        help="Format the comparison table as GitHub-flavored Markdown.",
    )
    return ap


def main(argv: list[str] | None = None) -> int:
    args = build_parser().parse_args(argv)
    if args.runs is not None and args.runs < 1:
        print("compare_cpp: --runs must be at least 1", file=sys.stderr)
        return 2
    if (
        not math.isfinite(args.timeout)
        or args.timeout <= 0.0
        or args.timeout > MAX_TIMEOUT_SECONDS
    ):
        print(
            f"compare_cpp: --timeout must be a positive finite number <= {int(MAX_TIMEOUT_SECONDS)}s",
            file=sys.stderr,
        )
        return 2
    external_bin = args.external_bin.resolve()
    if err := _validate_executable(external_bin, "--external-bin"):
        print(f"compare_cpp: {err}", file=sys.stderr)
        return 2
    nuxie_bin = args.nuxie_bin.resolve()
    outputs: list[tuple[str, Path]] = []
    if args.cpp_json is not None:
        outputs.append(("--cpp-json", args.cpp_json))
    if not args.cpp_only and args.nuxie_json_in is None and args.nuxie_json is not None:
        outputs.append(("--nuxie-json", args.nuxie_json))
    static_inputs: list[tuple[str, Path]] = [
        ("compare_cpp.py", Path(__file__)),
        ("--external-bin", external_bin),
    ]
    if not args.cpp_only and args.nuxie_json_in is not None:
        static_inputs.append(("--nuxie-json-in", args.nuxie_json_in))
    elif not args.cpp_only:
        static_inputs.append(("--nuxie-bin", nuxie_bin))
    static_inputs.extend(_collect_source_inputs(args.scripts))
    if err := _check_output_conflicts(outputs, static_inputs):
        print(f"compare_cpp: {err}", file=sys.stderr)
        return 2
    preloaded_nuxie_doc: dict[str, Any] | None = None
    if not args.cpp_only:
        if args.nuxie_json_in is not None:
            try:
                loaded = json.loads(args.nuxie_json_in.read_text(encoding="utf-8"))
            except (OSError, ValueError) as exc:
                print(
                    f"compare_cpp: failed to read --nuxie-json-in {args.nuxie_json_in}: {exc}",
                    file=sys.stderr,
                )
                return 2
            if not isinstance(loaded, dict):
                print(
                    f"compare_cpp: --nuxie-json-in {args.nuxie_json_in} must contain a JSON object",
                    file=sys.stderr,
                )
                return 2
            if loaded.get("schema") != SCHEMA:
                print(
                    f"compare_cpp: --nuxie-json-in has schema={loaded.get('schema')!r}, expected {SCHEMA}",
                    file=sys.stderr,
                )
                return 2
            if loaded.get("vm") != "nuxie":
                print(
                    f"compare_cpp: --nuxie-json-in has vm={loaded.get('vm')!r}, expected 'nuxie'",
                    file=sys.stderr,
                )
                return 2
            if not isinstance(loaded.get("benches"), dict):
                print(
                    f"compare_cpp: --nuxie-json-in {args.nuxie_json_in} is missing a 'benches' object",
                    file=sys.stderr,
                )
                return 2
            meta = loaded.get("meta")
            if meta is not None and not isinstance(meta, dict):
                print(
                    f"compare_cpp: --nuxie-json-in {args.nuxie_json_in} has invalid 'meta' field",
                    file=sys.stderr,
                )
                return 2
            clock = (meta or {}).get("clock")
            if clock != "wall" and not (clock is None and args.allow_unlabelled_clock):
                if clock is None:
                    print(
                        "compare_cpp: --nuxie-json-in is missing meta.clock='wall' "
                        "(record with `--meta clock=wall` or pass --allow-unlabelled-clock for legacy wall-clock files)",
                        file=sys.stderr,
                    )
                else:
                    print(
                        f"compare_cpp: --nuxie-json-in has meta.clock={clock!r}, expected 'wall' "
                        "(compare_cpp measures wall-clock ms)",
                        file=sys.stderr,
                    )
                return 2
            if "runs" in loaded:
                raw_runs = loaded["runs"]
                if (
                    isinstance(raw_runs, bool)
                    or not isinstance(raw_runs, int)
                    or raw_runs < 1
                ):
                    print(
                        f"compare_cpp: --nuxie-json-in {args.nuxie_json_in} has invalid 'runs'={raw_runs!r}",
                        file=sys.stderr,
                    )
                    return 2
            if err := _validate_passes_field(loaded, f"--nuxie-json-in {args.nuxie_json_in}"):
                print(f"compare_cpp: {err}", file=sys.stderr)
                return 2
            saved_runs = loaded.get("runs")
            if (
                saved_runs is not None
                and args.runs is not None
                and args.runs != saved_runs
            ):
                print(
                    f"compare_cpp: --runs {args.runs} does not match --nuxie-json-in "
                    f"runs={saved_runs} (omit --runs to reuse the saved pass count)",
                    file=sys.stderr,
                )
                return 2
            preloaded_nuxie_doc = loaded
        elif err := _validate_executable(nuxie_bin, "--nuxie-bin"):
            print(
                f"compare_cpp: {err} (build with `python3 tools/bazel/runtime.py build --release -p luau-bench --bin luau-bench` "
                "or pass --nuxie-json-in / --cpp-only)",
                file=sys.stderr,
            )
            return 2

    effective_runs = (
        args.runs
        if args.runs is not None
        else (
            preloaded_nuxie_doc["runs"]
            if preloaded_nuxie_doc is not None and "runs" in preloaded_nuxie_doc
            else 1
        )
    )

    with tempfile.TemporaryDirectory(prefix="luau_bench_cpp_") as tmp:
        tmp_dir = Path(tmp)
        if args.scripts is not None:
            scripts_dir = args.scripts
            if not scripts_dir.is_dir():
                print(
                    f"compare_cpp: --scripts directory not found: {scripts_dir}",
                    file=sys.stderr,
                )
                return 2
        else:
            scripts_dir = tmp_dir / "scripts"
            try:
                merge = subprocess.run(
                    [sys.executable, str(DEFAULT_MERGE_SCRIPT), "--out", str(scripts_dir)],
                    check=False,
                )
            except OSError as exc:
                print(f"compare_cpp: failed to launch merge.py: {exc}", file=sys.stderr)
                return 2
            if merge.returncode != 0:
                print("compare_cpp: merge.py failed", file=sys.stderr)
                return 2

        scripts = discover_scripts(
            scripts_dir,
            filter_substring=args.filter,
            include_nuxie=args.include_nuxie_benches,
        )
        if not scripts:
            print(
                f"compare_cpp: no matching .lua scripts in {scripts_dir}",
                file=sys.stderr,
            )
            return 2

        cpp_doc = run_external_suite(
            external_bin,
            scripts,
            runs=effective_runs,
            extra_args=args.external_args,
            timeout=args.timeout,
        )
        if args.cpp_json is not None:
            try:
                args.cpp_json.parent.mkdir(parents=True, exist_ok=True)
                args.cpp_json.write_text(
                    json.dumps(cpp_doc, indent=2, allow_nan=False) + "\n",
                    encoding="utf-8",
                )
            except OSError as exc:
                print(
                    f"compare_cpp: failed to write --cpp-json {args.cpp_json}: {exc}",
                    file=sys.stderr,
                )
                return 2
            print(f"compare_cpp: wrote {args.cpp_json}", file=sys.stderr)

        if args.cpp_only:
            summary = cpp_doc["summary"]
            gm = summary["geomean_ms"]
            gm_display = f"{gm:.3f}" if isinstance(gm, (int, float)) else "None"
            print(
                f"cpp: {summary['benches']} benches, {summary['ok']} ok, "
                f"geomean {gm_display} ms"
            )
            return 0 if summary["ok"] == summary["benches"] else 1

        selected_stems = {stem for stem, _ in scripts}
        nuxie_rc = 0
        nuxie_pass_err: str | None = None
        if preloaded_nuxie_doc is not None:
            nuxie_doc = filter_doc_to_scripts(preloaded_nuxie_doc, selected_stems)
        else:
            stage_out = tmp_dir / "nuxie_live.json"
            nuxie_scripts_dir = stage_scripts_dir(scripts, tmp_dir / "nuxie_scripts")
            live_timeout = min(
                args.timeout * max(1, len(scripts)) * max(1, effective_runs),
                1_000_000.0,
            )
            try:
                nuxie_doc, nuxie_rc = run_nuxie_live(
                    nuxie_bin,
                    nuxie_scripts_dir,
                    runs=effective_runs,
                    filter_substring=None,
                    stage_out=stage_out,
                    timeout=live_timeout,
                    json_out=args.nuxie_json,
                )
            except TimeoutError as exc:
                print(f"compare_cpp: {exc}", file=sys.stderr)
                return 1
            except RuntimeError as exc:
                print(f"compare_cpp: {exc}", file=sys.stderr)
                return 2
            nuxie_pass_err = _validate_passes_field(nuxie_doc, "live nuxie output")

        rows, only, failed = compare_docs(nuxie_doc, cpp_doc)
        print(format_comparison(rows, only, failed=failed, markdown=args.markdown))
        if nuxie_pass_err is not None:
            print(f"compare_cpp: {nuxie_pass_err}", file=sys.stderr)
        if nuxie_rc != 0:
            print(
                f"compare_cpp: nuxie runner exited with status {nuxie_rc}",
                file=sys.stderr,
            )
        return (
            0
            if (
                rows
                and not failed
                and (args.allow_partial or not only)
                and nuxie_rc == 0
                and nuxie_pass_err is None
            )
            else 1
        )


if __name__ == "__main__":
    sys.exit(main())
