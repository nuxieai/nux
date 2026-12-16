#!/usr/bin/env python3
"""Unit tests for `compare_cpp.py` using temporary stub executables (no C++ binary required)."""

from __future__ import annotations

import contextlib
import io
import json
import os
from pathlib import Path
import stat
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import compare_cpp


def _write_executable(path: Path, content: str) -> Path:
    path.write_text(content, encoding="utf-8")
    path.chmod(path.stat().st_mode | stat.S_IXUSR | stat.S_IXGRP | stat.S_IXOTH)
    return path


class CompareCppTests(unittest.TestCase):
    def test_parse_report_and_script_benches(self) -> None:
        self.assertEqual(
            compare_cpp.parse_report("|><|sieve|><|12.5|><|10.0|><|15.0||_||"),
            ("sieve", [12.5, 10.0, 15.0]),
        )
        self.assertIsNone(compare_cpp.parse_report("plain log line"))
        self.assertIsNone(compare_cpp.parse_report("|><|only_desc||_||"))
        self.assertIsNone(compare_cpp.parse_report("|><|nan|><|nan||_||"))

        single = compare_cpp.script_benches(
            "tests__sieve", ["noise", "|><|sieve|><|10.0|><|20.0||_||"]
        )
        self.assertEqual(single, [("tests__sieve", [10.0, 20.0])])

        multi = compare_cpp.script_benches(
            "micro_tests__test_TableSort",
            [
                "|><|100 numbers|><|4.0|><|6.0||_||",
                "|><|12 strings|><|8.0|><|10.0||_||",
            ],
        )
        self.assertEqual(
            multi,
            [
                ("micro_tests__test_TableSort/100 numbers", [4.0, 6.0]),
                ("micro_tests__test_TableSort/12 strings", [8.0, 10.0]),
            ],
        )

    def test_stub_cpp_runner_json_and_comparison(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "tests__sieve.lua").write_text("-- sieve\n", encoding="utf-8")
            (scripts_dir / "micro_tests__multi.lua").write_text(
                "-- multi\n", encoding="utf-8"
            )
            (scripts_dir / "nuxie__audio.lua").write_text(
                "-- host only\n", encoding="utf-8"
            )

            # Stub external C++ `luau` CLI: prints deterministic bench.runCode lines
            # and checks that extra flags are forwarded and LUAU_BENCH_CLOCK is unset.
            stub_cpp = _write_executable(
                root / "fake_luau.py",
                f"""#!{sys.executable}
import os, sys
from pathlib import Path
assert "LUAU_BENCH_CLOCK" not in os.environ, "wall clock must unset LUAU_BENCH_CLOCK"
args = sys.argv[1:]
script = Path(args[-1]).stem
scale = 2.0 if "--slow" in args else 1.0
if script == "tests__sieve":
    print(f"|><|sieve|><|{{10.0 * scale}}|><|{{12.0 * scale}}|><|{{14.0 * scale}}||_||")
elif script == "micro_tests__multi":
    print(f"|><|case a|><|{{4.0 * scale}}|><|{{6.0 * scale}}||_||")
    print(f"|><|case b|><|{{8.0 * scale}}|><|{{10.0 * scale}}||_||")
else:
    sys.stderr.write(f"unexpected script: {{script}}\\n")
    sys.exit(1)
""",
            )

            # Existing nuxie wall-clock schema-1 JSON to compare against.
            nuxie_json = root / "nuxie.json"
            nuxie_doc = {
                "schema": 1,
                "vm": "nuxie",
                "runs": 2,
                "meta": {"clock": "wall"},
                "passes": [
                    {"pass": 1, "over_max_load": False},
                    {"pass": 2, "over_max_load": False},
                ],
                "summary": {"benches": 3, "ok": 3, "geomean_ms": 15.0},
                "benches": {
                    "tests__sieve": {
                        "status": "ok",
                        "median_ms": 24.0,
                        "pass_medians_ms": [22.0, 26.0],
                    },
                    "micro_tests__multi/case a": {
                        "status": "ok",
                        "median_ms": 10.0,
                        "pass_medians_ms": [9.0, 11.0],
                    },
                    "micro_tests__multi/case b": {
                        "status": "ok",
                        "median_ms": 9.0,
                        "pass_medians_ms": [8.5, 9.5],
                    },
                },
            }
            nuxie_json.write_text(json.dumps(nuxie_doc), encoding="utf-8")
            cpp_json = root / "cpp.json"

            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--runs",
                        "2",
                        "--nuxie-json-in",
                        str(nuxie_json),
                        "--cpp-json",
                        str(cpp_json),
                        "--markdown",
                    ]
                )
            self.assertEqual(rc, 0)
            out = stdout.getvalue()
            # sieve: 24/12 = 2.00x, case a: 10/5 = 2.00x, case b: 9/9 = 1.00x
            self.assertIn("| `tests__sieve` | 12.000 | 24.000 | 2.00x |", out)
            self.assertIn(
                "| `micro_tests__multi/case a` | 5.000 | 10.000 | 2.00x |", out
            )
            self.assertIn(
                "| `micro_tests__multi/case b` | 9.000 | 9.000 | 1.00x |", out
            )
            self.assertIn("benches compared: 3; only in one file: none", out)
            self.assertIn("nuxie/cpp geomean 1.587x", out)

            saved = json.loads(cpp_json.read_text(encoding="utf-8"))
            self.assertEqual(saved["schema"], 1)
            self.assertEqual(saved["vm"], "cpp")
            self.assertEqual(saved["runs"], 2)
            self.assertEqual(saved["meta"]["clock"], "wall")
            self.assertEqual(saved["summary"]["ok"], 3)
            self.assertNotIn("nuxie__audio", saved["benches"])

            # Verify --external-arg forwarding and --cpp-only + --filter.
            cpp_filtered = root / "cpp_filtered.json"
            stdout2 = io.StringIO()
            with contextlib.redirect_stdout(stdout2):
                rc2 = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--external-arg=--slow",
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "sieve",
                        "--cpp-only",
                        "--cpp-json",
                        str(cpp_filtered),
                    ]
                )
            self.assertEqual(rc2, 0)
            saved2 = json.loads(cpp_filtered.read_text(encoding="utf-8"))
            self.assertEqual(list(saved2["benches"].keys()), ["tests__sieve"])
            self.assertEqual(saved2["benches"]["tests__sieve"]["median_ms"], 24.0)

    def test_live_nuxie_runner_invocation_and_error_handling(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "tests__sieve.lua").write_text("-- sieve\n", encoding="utf-8")

            stub_cpp = _write_executable(
                root / "fake_cpp.py",
                f"""#!{sys.executable}
print("|><|sieve|><|10.0||_||")
""",
            )
            stub_nuxie = _write_executable(
                root / "fake_nuxie.py",
                f"""#!{sys.executable}
import json, os, sys
from pathlib import Path
assert "LUAU_BENCH_CLOCK" not in os.environ
args = sys.argv[1:]
assert "--full-precision" in args, f"expected --full-precision in {{args}}"
assert "--strict-reports" in args, f"expected --strict-reports in {{args}}"
json_path = Path(args[args.index("--json") + 1])
doc = {{
    "schema": 1,
    "vm": "nuxie",
    "runs": 1,
    "meta": {{"clock": "wall"}},
    "passes": [{{"pass": 1, "over_max_load": False}}],
    "summary": {{"benches": 1, "ok": 1, "geomean_ms": 15.0}},
    "benches": {{
        "tests__sieve": {{"status": "ok", "median_ms": 15.0, "pass_medians_ms": [15.0]}}
    }},
}}
json_path.write_text(json.dumps(doc), encoding="utf-8")
""",
            )
            nuxie_out = root / "out_nuxie.json"
            stdout = io.StringIO()
            old_clock = os.environ.get("LUAU_BENCH_CLOCK")
            os.environ["LUAU_BENCH_CLOCK"] = "instructions"
            try:
                with contextlib.redirect_stdout(stdout):
                    rc = compare_cpp.main(
                        [
                            "--external-bin",
                            str(stub_cpp),
                            "--nuxie-bin",
                            str(stub_nuxie),
                            "--scripts",
                            str(scripts_dir),
                            "--nuxie-json",
                            str(nuxie_out),
                        ]
                    )
            finally:
                if old_clock is None:
                    os.environ.pop("LUAU_BENCH_CLOCK", None)
                else:
                    os.environ["LUAU_BENCH_CLOCK"] = old_clock
            self.assertEqual(rc, 0)
            self.assertTrue(nuxie_out.exists())
            self.assertIn("1.50x", stdout.getvalue())

            # Missing external binary fails cleanly with exit code 2.
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_missing = compare_cpp.main(
                    ["--external-bin", str(root / "does_not_exist")]
                )
            self.assertEqual(rc_missing, 2)
            self.assertIn("does not exist", stderr.getvalue())

    def test_relative_bin_clock_mismatch_stale_json_and_partial_pass_failure(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "micro_tests__test_Factorial.lua").write_text(
                "-- stub\n", encoding="utf-8"
            )
            _write_executable(
                root / "luau",
                f"""#!{sys.executable}
print("|><|Factorial|><|2.0||_||")
""",
            )
            failing_nuxie = _write_executable(
                root / "failing_nuxie",
                f"""#!{sys.executable}
import sys
sys.exit(2)
""",
            )
            flaky_cpp = _write_executable(
                root / "flaky_cpp",
                f"""#!{sys.executable}
import sys
from pathlib import Path
marker = Path({str(root / "pass1_done")!r})
if not marker.exists():
    marker.write_text("1", encoding="utf-8")
    print("|><|case a|><|1.0||_||")
    print("|><|case b|><|2.0||_||")
else:
    sys.stderr.write("boom on pass 2\\n")
    sys.exit(1)
""",
            )

            # 1. Relative `--external-bin ./luau` resolves and runs cleanly.
            old_cwd = os.getcwd()
            os.chdir(root)
            try:
                stdout = io.StringIO()
                with contextlib.redirect_stdout(stdout):
                    rc_rel = compare_cpp.main(
                        [
                            "--external-bin",
                            "./luau",
                            "--scripts",
                            "scripts",
                            "--cpp-only",
                        ]
                    )
                self.assertEqual(rc_rel, 0)
                self.assertIn("1 benches, 1 ok", stdout.getvalue())
            finally:
                os.chdir(old_cwd)

            # 2. `--nuxie-json-in` with `meta.clock = "instructions"` is rejected.
            instr_json = root / "instr.json"
            instr_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "meta": {"clock": "instructions"},
                        "benches": {
                            "micro_tests__test_Factorial": {
                                "status": "ok",
                                "median_ms": 1200.0,
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_clock = compare_cpp.main(
                    [
                        "--external-bin",
                        str(root / "luau"),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(instr_json),
                    ]
                )
            self.assertEqual(rc_clock, 2)
            self.assertIn("instructions", stderr.getvalue())

            # 3. Failed `--nuxie-bin` never silently reuses a pre-existing `--nuxie-json`.
            stale_out = root / "stale_nuxie.json"
            stale_out.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "meta": {"clock": "wall"},
                        "benches": {
                            "micro_tests__test_Factorial": {
                                "status": "ok",
                                "median_ms": 12.0,
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_stale = compare_cpp.main(
                    [
                        "--external-bin",
                        str(root / "luau"),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-bin",
                        str(failing_nuxie),
                        "--nuxie-json",
                        str(stale_out),
                    ]
                )
            self.assertEqual(rc_stale, 2)
            self.assertIn("without writing JSON", stderr.getvalue())

            # 4. Multi-bench script failing on pass 2 marks pass-1 benches as error.
            flaky_json = root / "flaky.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_flaky = compare_cpp.main(
                    [
                        "--external-bin",
                        str(flaky_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--runs",
                        "2",
                        "--cpp-only",
                        "--cpp-json",
                        str(flaky_json),
                    ]
                )
            self.assertEqual(rc_flaky, 1)
            flaky_doc = json.loads(flaky_json.read_text(encoding="utf-8"))
            self.assertEqual(flaky_doc["summary"]["ok"], 0)
            self.assertEqual(
                flaky_doc["benches"]["micro_tests__test_Factorial/case a"]["status"],
                "error",
            )
            self.assertEqual(
                flaky_doc["benches"]["micro_tests__test_Factorial/case b"]["status"],
                "error",
            )

            # 5. Non-positive `--timeout` fails cleanly with exit code 2.
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_timeout = compare_cpp.main(
                    [
                        "--external-bin",
                        str(root / "luau"),
                        "--timeout",
                        "0",
                    ]
                )
            self.assertEqual(rc_timeout, 2)
            self.assertIn("--timeout", stderr.getvalue())

    def test_inconsistent_duplicate_passes_vm_schema_and_non_utf8_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "micro_tests__test_Factorial.lua").write_text(
                "-- stub\n", encoding="utf-8"
            )

            # 1. Script emits 2 reports on pass 1 and only 1 report on pass 2.
            inconsistent_cpp = _write_executable(
                root / "inconsistent_cpp",
                f"""#!{sys.executable}
from pathlib import Path
marker = Path({str(root / "inconsistent_p1")!r})
if not marker.exists():
    marker.write_text("1", encoding="utf-8")
    print("|><|a|><|1.0||_||")
    print("|><|b|><|2.0||_||")
else:
    print("|><|a|><|1.1||_||")
""",
            )
            inc_json = root / "inc.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_inc = compare_cpp.main(
                    [
                        "--external-bin",
                        str(inconsistent_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--runs",
                        "2",
                        "--cpp-only",
                        "--cpp-json",
                        str(inc_json),
                    ]
                )
            self.assertEqual(rc_inc, 1)
            inc_doc = json.loads(inc_json.read_text(encoding="utf-8"))
            self.assertEqual(inc_doc["summary"]["ok"], 0)
            for bid in (
                "micro_tests__test_Factorial",
                "micro_tests__test_Factorial/a",
                "micro_tests__test_Factorial/b",
            ):
                self.assertEqual(inc_doc["benches"][bid]["status"], "error")

            # 2. Duplicate report id within a single pass is rejected as error.
            dup_cpp = _write_executable(
                root / "dup_cpp",
                f"""#!{sys.executable}
print("|><|same|><|1.0||_||")
print("|><|same|><|2.0||_||")
""",
            )
            dup_json = root / "dup.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_dup = compare_cpp.main(
                    [
                        "--external-bin",
                        str(dup_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--cpp-only",
                        "--cpp-json",
                        str(dup_json),
                    ]
                )
            self.assertEqual(rc_dup, 1)
            dup_doc = json.loads(dup_json.read_text(encoding="utf-8"))
            self.assertEqual(dup_doc["summary"]["ok"], 0)

            # 3. `--nuxie-json-in` rejects non-nuxie VM (e.g. luaur) and bad schema.
            luaur_json = root / "luaur.json"
            luaur_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "luaur",
                        "benches": {
                            "micro_tests__test_Factorial": {
                                "status": "ok",
                                "median_ms": 5.0,
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_vm = compare_cpp.main(
                    [
                        "--external-bin",
                        str(dup_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(luaur_json),
                    ]
                )
            self.assertEqual(rc_vm, 2)
            self.assertIn("expected 'nuxie'", stderr.getvalue())

            bad_schema_json = root / "bad_schema.json"
            bad_schema_json.write_text(
                json.dumps({"schema": 99, "vm": "nuxie", "benches": {}}),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_schema = compare_cpp.main(
                    [
                        "--external-bin",
                        str(dup_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(bad_schema_json),
                    ]
                )
            self.assertEqual(rc_schema, 2)
            self.assertIn("schema", stderr.getvalue())

            # 4. Non-UTF-8 bytes in stdout/stderr do not abort the suite.
            raw_bytes_cpp = _write_executable(
                root / "raw_bytes_cpp",
                f"""#!{sys.executable}
import sys
sys.stdout.buffer.write(b"diag: \\xff\\xfe\\n|><|Factorial|><|3.25||_||\\n")
sys.stderr.buffer.write(b"warn: \\x80\\x81\\n")
""",
            )
            raw_json = root / "raw.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_raw = compare_cpp.main(
                    [
                        "--external-bin",
                        str(raw_bytes_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--cpp-only",
                        "--cpp-json",
                        str(raw_json),
                    ]
                )
            self.assertEqual(rc_raw, 0)
            raw_doc = json.loads(raw_json.read_text(encoding="utf-8"))
            self.assertEqual(raw_doc["summary"]["ok"], 1)
            self.assertEqual(
                raw_doc["benches"]["micro_tests__test_Factorial"]["median_ms"], 3.25
            )

    def test_unlabelled_clock_partial_failures_and_invalid_samples(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "tests__good.lua").write_text("-- good\n", encoding="utf-8")
            (scripts_dir / "tests__broken.lua").write_text(
                "-- broken\n", encoding="utf-8"
            )
            stub_cpp = _write_executable(
                root / "partial_cpp",
                f"""#!{sys.executable}
import sys
from pathlib import Path
stem = Path(sys.argv[-1]).stem
if stem == "tests__good":
    print("|><|good|><|5.0||_||")
else:
    sys.stderr.write("cpp failed\\n")
    sys.exit(1)
""",
            )

            # 1. Unlabelled `meta` (missing `clock`) is rejected by default and
            #    accepted only with `--allow-unlabelled-clock`.
            unlabelled_json = root / "unlabelled.json"
            unlabelled_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "benches": {
                            "tests__good": {
                                "status": "ok",
                                "median_ms": 10.0,
                                "pass_medians_ms": [10.0],
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_default = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "good",
                        "--nuxie-json-in",
                        str(unlabelled_json),
                    ]
                )
            self.assertEqual(rc_default, 2)
            self.assertIn("--allow-unlabelled-clock", stderr.getvalue())

            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_allowed = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "good",
                        "--nuxie-json-in",
                        str(unlabelled_json),
                        "--allow-unlabelled-clock",
                    ]
                )
            self.assertEqual(rc_allowed, 0)
            self.assertIn("2.00x", stdout.getvalue())

            # Explicit non-wall clock is still rejected even with --allow-unlabelled-clock.
            instr_json = root / "instr.json"
            instr_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "meta": {"clock": "instructions"},
                        "benches": {},
                    }
                ),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_instr = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "good",
                        "--nuxie-json-in",
                        str(instr_json),
                        "--allow-unlabelled-clock",
                    ]
                )
            self.assertEqual(rc_instr, 2)
            self.assertIn("instructions", stderr.getvalue())

            # 2. Both VMs fail `tests__broken` while `tests__good` succeeds:
            #    prints partial ratio, reports failed bench, and exits nonzero.
            both_fail_json = root / "both_fail.json"
            both_fail_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "meta": {"clock": "wall"},
                        "benches": {
                            "tests__good": {
                                "status": "ok",
                                "median_ms": 10.0,
                                "pass_medians_ms": [10.0],
                            },
                            "tests__broken": {
                                "status": "error",
                                "errors": ["nuxie failed"],
                            },
                        },
                    }
                ),
                encoding="utf-8",
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_partial = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(both_fail_json),
                    ]
                )
            self.assertEqual(rc_partial, 1)
            out_partial = stdout.getvalue()
            self.assertIn("2.00x", out_partial)
            self.assertIn("failed/invalid benches: ['tests__broken']", out_partial)

            # 3. Null/non-finite timing samples in scope do not raise TypeError
            #    and are reported as failed/invalid while valid benches still render.
            nonfinite_json = root / "nonfinite.json"
            nonfinite_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "meta": {"clock": "wall"},
                        "benches": {
                            "tests__good": {
                                "status": "ok",
                                "median_ms": 10.0,
                                "pass_medians_ms": [10.0],
                            },
                            "tests__good/nan": {
                                "status": "ok",
                                "median_ms": None,
                                "pass_medians_ms": [None],
                            },
                        },
                    }
                ),
                encoding="utf-8",
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_nan = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "good",
                        "--nuxie-json-in",
                        str(nonfinite_json),
                    ]
                )
            self.assertEqual(rc_nan, 1)
            out_nan = stdout.getvalue()
            self.assertIn("2.00x", out_nan)
            self.assertIn("failed/invalid benches: ['tests__good/nan']", out_nan)

            # 4. External binary emitting one valid report + one NaN report, one
            #    truncated report (missing `||_||`), or a negative timing must fail.
            mixed_nan_cpp = _write_executable(
                root / "mixed_nan_cpp",
                f"""#!{sys.executable}
print("|><|good|><|5.0||_||")
print("|><|bad|><|NaN||_||")
""",
            )
            truncated_cpp = _write_executable(
                root / "truncated_cpp",
                f"""#!{sys.executable}
print("|><|good|><|5.0||_||")
print("|><|truncated|><|6.0")
""",
            )
            neg_cpp = _write_executable(
                root / "neg_cpp",
                f"""#!{sys.executable}
print("|><|neg|><|-1.5||_||")
""",
            )
            for label, runner in [
                ("mixed_nan", mixed_nan_cpp),
                ("truncated", truncated_cpp),
                ("neg", neg_cpp),
            ]:
                out_json = root / f"{label}.json"
                stdout = io.StringIO()
                with contextlib.redirect_stdout(stdout):
                    rc_bad = compare_cpp.main(
                        [
                            "--external-bin",
                            str(runner),
                            "--scripts",
                            str(scripts_dir),
                            "--filter",
                            "good",
                            "--cpp-only",
                            "--cpp-json",
                            str(out_json),
                        ]
                    )
                self.assertEqual(rc_bad, 1, f"{label} must fail")
                doc = json.loads(out_json.read_text(encoding="utf-8"))
                self.assertEqual(doc["summary"]["ok"], 0, f"{label} must have 0 ok")
                self.assertEqual(
                    doc["benches"]["tests__good"]["status"],
                    "error",
                    f"{label} must mark script error",
                )

    def test_selected_script_scope_sub_microsecond_timings_and_incomplete_nuxie_passes(
        self,
    ) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "tests__fast.lua").write_text("-- fast\n", encoding="utf-8")
            (scripts_dir / "tests__other.lua").write_text("-- other\n", encoding="utf-8")
            (scripts_dir / "nuxie__host_only.lua").write_text(
                "-- excluded from C++ by default\n", encoding="utf-8"
            )

            # 1. Sub-0.5us positive timing (0.0004 ms) is preserved without rounding to 0.0.
            fast_cpp = _write_executable(
                root / "fast_cpp",
                f"""#!{sys.executable}
print("|><|fast|><|0.0004||_||")
""",
            )
            # Live Nuxie runner checks that only selected scripts were staged (no
            # excluded `nuxie__*` or filtered-out `tests__other`).
            scoped_nuxie = _write_executable(
                root / "scoped_nuxie",
                f"""#!{sys.executable}
import json, sys
from pathlib import Path
args = sys.argv[1:]
assert "--full-precision" in args, f"expected --full-precision in {{args}}"
assert "--strict-reports" in args, f"expected --strict-reports in {{args}}"
sdir = Path(args[args.index("--scripts") + 1])
stems = sorted(p.stem for p in sdir.glob("*.lua"))
assert stems == ["tests__fast"], f"unexpected staged scripts: {{stems}}"
json_path = Path(args[args.index("--json") + 1])
doc = {{
    "schema": 1,
    "vm": "nuxie",
    "runs": 1,
    "meta": {{"clock": "wall"}},
    "passes": [{{"pass": 1, "over_max_load": False}}],
    "summary": {{"benches": 1, "ok": 1, "geomean_ms": 0.0008}},
    "benches": {{
        "tests__fast": {{
            "status": "ok",
            "median_ms": 0.0008,
            "pass_medians_ms": [0.0008],
        }}
    }},
}}
json_path.write_text(json.dumps(doc), encoding="utf-8")
""",
            )
            cpp_fast_json = root / "cpp_fast.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_live = compare_cpp.main(
                    [
                        "--external-bin",
                        str(fast_cpp),
                        "--nuxie-bin",
                        str(scoped_nuxie),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "fast",
                        "--cpp-json",
                        str(cpp_fast_json),
                    ]
                )
            self.assertEqual(rc_live, 0)
            self.assertIn("2.00x", stdout.getvalue())
            cpp_doc = json.loads(cpp_fast_json.read_text(encoding="utf-8"))
            self.assertEqual(
                cpp_doc["benches"]["tests__fast"]["pass_medians_ms"], [0.0004]
            )

            # 2. Saved full-suite Nuxie JSON with unrelated failed benches outside
            #    the selected `--filter` scope succeeds cleanly.
            full_suite_nuxie = root / "full_suite_nuxie.json"
            full_suite_nuxie.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 1,
                        "meta": {"clock": "wall"},
                        "benches": {
                            "tests__fast": {
                                "status": "ok",
                                "median_ms": 0.0008,
                                "pass_medians_ms": [0.0008],
                            },
                            "tests__other": {
                                "status": "error",
                                "errors": ["unrelated failure"],
                            },
                            "nuxie__host_only": {
                                "status": "error",
                                "errors": ["excluded host bench failure"],
                            },
                        },
                    }
                ),
                encoding="utf-8",
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_filtered_saved = compare_cpp.main(
                    [
                        "--external-bin",
                        str(fast_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "fast",
                        "--nuxie-json-in",
                        str(full_suite_nuxie),
                    ]
                )
            self.assertEqual(rc_filtered_saved, 0)
            self.assertIn("2.00x", stdout.getvalue())
            self.assertNotIn("failed/invalid", stdout.getvalue())

            # 3. Incomplete Nuxie pass series (len(pass_medians_ms) < runs) is
            #    rejected as failed/invalid and causes exit code 1.
            partial_nuxie = root / "partial_nuxie.json"
            partial_nuxie.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 2,
                        "meta": {"clock": "wall"},
                        "benches": {
                            "tests__fast/a": {
                                "status": "ok",
                                "median_ms": 1.0,
                                "pass_medians_ms": [0.8, 1.2],
                            },
                            "tests__fast/b": {
                                "status": "ok",
                                "median_ms": 2.0,
                                "pass_medians_ms": [2.0],
                            },
                        },
                    }
                ),
                encoding="utf-8",
            )
            two_case_cpp = _write_executable(
                root / "two_case_cpp",
                f"""#!{sys.executable}
print("|><|a|><|0.5||_||")
print("|><|b|><|1.0||_||")
""",
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_incomplete = compare_cpp.main(
                    [
                        "--external-bin",
                        str(two_case_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "fast",
                        "--runs",
                        "2",
                        "--nuxie-json-in",
                        str(partial_nuxie),
                    ]
                )
            self.assertEqual(rc_incomplete, 1)
            out_inc = stdout.getvalue()
            self.assertIn("2.00x", out_inc)
            self.assertIn("failed/invalid benches: ['tests__fast/b']", out_inc)

            # 4. Large finite samples (two 1e308 values across 2 passes) do not
            #    overflow median to Infinity and emit strictly valid JSON.
            huge_cpp = _write_executable(
                root / "huge_cpp",
                f"""#!{sys.executable}
print("|><|huge|><|1e308|><|1e308||_||")
""",
            )
            huge_json = root / "huge.json"
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_huge = compare_cpp.main(
                    [
                        "--external-bin",
                        str(huge_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "fast",
                        "--runs",
                        "2",
                        "--cpp-only",
                        "--cpp-json",
                        str(huge_json),
                    ]
                )
            self.assertEqual(rc_huge, 0)
            raw_huge_text = huge_json.read_text(encoding="utf-8")
            self.assertNotIn("Infinity", raw_huge_text)
            huge_doc = json.loads(raw_huge_text)
            self.assertEqual(huge_doc["benches"]["tests__fast"]["median_ms"], 1e308)

            # 5. Huge JSON integer (10**400) in `--nuxie-json-in` does not crash
            #    with OverflowError; it marks that bench invalid and renders valid ones.
            overflow_int_json = root / "overflow_int.json"
            overflow_int_json.write_text(
                '{"schema":1,"vm":"nuxie","runs":1,"meta":{"clock":"wall"},"benches":{'
                '"tests__fast/a":{"status":"ok","median_ms":1.0,"pass_medians_ms":[1.0]},'
                f'"tests__fast/b":{{"status":"ok","median_ms":{10**400},"pass_medians_ms":[{10**400}]}}'
                "}}",
                encoding="utf-8",
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_ovf = compare_cpp.main(
                    [
                        "--external-bin",
                        str(two_case_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "fast",
                        "--nuxie-json-in",
                        str(overflow_int_json),
                    ]
                )
            self.assertEqual(rc_ovf, 1)
            out_ovf = stdout.getvalue()
            self.assertIn("2.00x", out_ovf)
            self.assertIn("failed/invalid benches: ['tests__fast/b']", out_ovf)

    def test_unmatched_benches_loaded_host_json_and_huge_timeout(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "tests__a.lua").write_text("-- a\n", encoding="utf-8")
            (scripts_dir / "tests__b.lua").write_text("-- b\n", encoding="utf-8")

            marker = root / "cpp_ran"
            stub_cpp = _write_executable(
                root / "stub_cpp",
                f"""#!{sys.executable}
import sys
from pathlib import Path
Path({str(marker)!r}).write_text("ran", encoding="utf-8")
stem = Path(sys.argv[-1]).stem
print(f"|><|{{stem}}|><|1.0||_||")
""",
            )

            # 1. Saved JSON with a pass flagged `over_max_load: true` is rejected
            #    with exit 2 before launching the external C++ binary.
            loaded_json = root / "loaded.json"
            loaded_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 1,
                        "meta": {"clock": "wall"},
                        "passes": [
                            {
                                "pass": 1,
                                "seconds": 1.0,
                                "load_before": [10.0],
                                "load_after": [10.0],
                                "over_max_load": True,
                            }
                        ],
                        "benches": {
                            "tests__a": {
                                "status": "ok",
                                "median_ms": 1.0,
                                "pass_medians_ms": [1.0],
                            },
                            "tests__b": {
                                "status": "ok",
                                "median_ms": 1.0,
                                "pass_medians_ms": [1.0],
                            },
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_loaded = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(loaded_json),
                    ]
                )
            self.assertEqual(rc_loaded, 2)
            self.assertIn("over_max_load", stderr.getvalue())
            self.assertFalse(marker.exists())

            # 2. Huge `--timeout 1e20` fails cleanly with exit 2 (no OverflowError).
            stderr = io.StringIO()
            with contextlib.redirect_stderr(stderr):
                rc_huge_timeout = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--timeout",
                        "1e20",
                        "--cpp-only",
                    ]
                )
            self.assertEqual(rc_huge_timeout, 2)
            self.assertIn("--timeout", stderr.getvalue())
            self.assertFalse(marker.exists())

            # 3. Missing selected benchmark in `--nuxie-json-in` prints partial results
            #    but exits 1 unless `--allow-partial` is passed.
            partial_json = root / "partial.json"
            partial_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 1,
                        "meta": {"clock": "wall"},
                        "passes": [{"pass": 1, "over_max_load": False}],
                        "benches": {
                            "tests__a": {
                                "status": "ok",
                                "median_ms": 2.0,
                                "pass_medians_ms": [2.0],
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stdout = io.StringIO()
            with contextlib.redirect_stdout(stdout):
                rc_unmatched = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(partial_json),
                    ]
                )
            self.assertEqual(rc_unmatched, 1)
            out_unmatched = stdout.getvalue()
            self.assertIn("2.00x", out_unmatched)
            self.assertIn("only in one file: ['tests__b']", out_unmatched)

            stdout2 = io.StringIO()
            with contextlib.redirect_stdout(stdout2):
                rc_allow_partial = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(partial_json),
                        "--allow-partial",
                    ]
                )
            self.assertEqual(rc_allow_partial, 0)
            self.assertIn("only in one file: ['tests__b']", stdout2.getvalue())

    def test_live_nuxie_nonzero_exit_invalid_metadata_and_trailing_whitespace(self) -> None:
        # 1. Trailing spaces/tabs after `||_||` are normalized just like Rust `trim_end()`.
        self.assertEqual(
            compare_cpp.parse_report("|><|case|><|1.0||_||   \t "),
            ("case", [1.0]),
        )
        self.assertEqual(
            compare_cpp.parse_script_reports("case", ["|><|case|><|1.0||_||   \t"]),
            ([("case", [1.0])], None),
        )

        # 2. Explicit invalid `runs`, `pass_medians_ms: None`, or `median_ms: None`
        #    are rejected rather than silently falling back.
        self.assertEqual(
            compare_cpp.classify_benches(
                {
                    "runs": 0,
                    "benches": {"case": {"status": "ok", "pass_medians_ms": [1.0]}},
                }
            ),
            ({}, ["case"]),
        )
        self.assertEqual(
            compare_cpp.classify_benches(
                {
                    "runs": 3,
                    "benches": {
                        "case": {
                            "status": "ok",
                            "pass_medians_ms": None,
                            "median_ms": 1.0,
                        }
                    },
                }
            ),
            ({}, ["case"]),
        )
        self.assertEqual(
            compare_cpp.classify_benches(
                {
                    "runs": 3,
                    "benches": {
                        "case": {
                            "status": "ok",
                            "pass_medians_ms": [1.0, 2.0, 3.0],
                            "median_ms": None,
                        }
                    },
                }
            ),
            ({}, ["case"]),
        )

        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            scripts_dir = root / "scripts"
            scripts_dir.mkdir()
            (scripts_dir / "case.lua").write_text("-- case\n", encoding="utf-8")

            stub_cpp = _write_executable(
                root / "stub_cpp",
                f"""#!{sys.executable}
print("|><|case|><|1.0||_||   ")
""",
            )

            # 3. Live Nuxie runner exiting nonzero (e.g. wrapper adding --max-load)
            #    still prints comparison diagnostics but exits 1.
            loaded_nuxie = _write_executable(
                root / "loaded_nuxie",
                f"""#!{sys.executable}
import json, sys
from pathlib import Path
args = sys.argv[1:]
json_path = Path(args[args.index("--json") + 1])
doc = {{
    "schema": 1,
    "vm": "nuxie",
    "runs": 1,
    "meta": {{"clock": "wall"}},
    "passes": [{{"pass": 1, "over_max_load": True}}],
    "benches": {{
        "case": {{"status": "ok", "median_ms": 1.0, "pass_medians_ms": [1.0]}}
    }},
}}
json_path.write_text(json.dumps(doc), encoding="utf-8")
sys.exit(1)
""",
            )
            stdout = io.StringIO()
            stderr = io.StringIO()
            with contextlib.redirect_stdout(stdout), contextlib.redirect_stderr(stderr):
                rc_live_fail = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(loaded_nuxie),
                        "--scripts",
                        str(scripts_dir),
                    ]
                )
            self.assertEqual(rc_live_fail, 1)
            self.assertIn("1.00x", stdout.getvalue())
            self.assertIn("exited with status 1", stderr.getvalue())
            self.assertIn("over_max_load", stderr.getvalue())

            # 4. Imported `--nuxie-json-in` with invalid `runs: 0` fails with exit 2
            #    before invoking the external binary.
            bad_runs_json = root / "bad_runs.json"
            bad_runs_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 0,
                        "meta": {"clock": "wall"},
                        "benches": {
                            "case": {
                                "status": "ok",
                                "median_ms": 1.0,
                                "pass_medians_ms": [1.0],
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr2 = io.StringIO()
            with contextlib.redirect_stderr(stderr2):
                rc_bad_runs = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(bad_runs_json),
                    ]
                )
            self.assertEqual(rc_bad_runs, 2)
            self.assertIn("invalid 'runs'", stderr2.getvalue())

            # 5. Saved `--nuxie-json-in` with `runs: 3` and pass medians `[1, 2, 2]`
            #    defaults C++ to 3 passes, aggregates by median (`2.0`), and rejects
            #    an explicit `--runs 1` mismatch with exit 2.
            three_pass_nuxie = root / "three_pass.json"
            three_pass_nuxie.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 3,
                        "meta": {"clock": "wall"},
                        "benches": {
                            "case": {
                                "status": "ok",
                                "median_ms": 2.0,
                                "pass_medians_ms": [1.0, 2.0, 2.0],
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            cpp_three_json = root / "cpp_three.json"
            stdout3 = io.StringIO()
            with contextlib.redirect_stdout(stdout3):
                rc_default_runs = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(three_pass_nuxie),
                        "--cpp-json",
                        str(cpp_three_json),
                    ]
                )
            self.assertEqual(rc_default_runs, 0)
            self.assertEqual(
                json.loads(cpp_three_json.read_text(encoding="utf-8"))["runs"], 3
            )
            # Nuxie median is 2.0 (not min 1.0), C++ is 1.0 -> 2.00x.
            self.assertIn("2.00x", stdout3.getvalue())

            stderr3 = io.StringIO()
            with contextlib.redirect_stderr(stderr3):
                rc_mismatch = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--runs",
                        "1",
                        "--nuxie-json-in",
                        str(three_pass_nuxie),
                    ]
                )
            self.assertEqual(rc_mismatch, 2)
            self.assertIn("does not match --nuxie-json-in runs=3", stderr3.getvalue())

            # 6. Executable `--nuxie-bin` that fails to launch with OSError (e.g.
            #    invalid shebang/wrong arch) returns exit 2 cleanly without traceback.
            bad_exec_nuxie = _write_executable(
                root / "bad_exec_nuxie",
                "#!/nonexistent_interpreter_path_for_test\n",
            )
            stderr4 = io.StringIO()
            with contextlib.redirect_stderr(stderr4):
                rc_bad_exec = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(bad_exec_nuxie),
                        "--scripts",
                        str(scripts_dir),
                    ]
                )
            self.assertEqual(rc_bad_exec, 2)
            self.assertIn("failed to launch nuxie runner", stderr4.getvalue())

            # 7. Output path aliasing (`--cpp-json` == `--nuxie-json-in` or `--nuxie-json`)
            #    fails cleanly with exit 2 without overwriting the saved baseline.
            before_bytes = three_pass_nuxie.read_text(encoding="utf-8")
            stderr5 = io.StringIO()
            with contextlib.redirect_stderr(stderr5):
                rc_alias_in = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(three_pass_nuxie),
                        "--cpp-json",
                        str(three_pass_nuxie),
                    ]
                )
            self.assertEqual(rc_alias_in, 2)
            self.assertIn("must not alias --nuxie-json-in", stderr5.getvalue())
            self.assertEqual(three_pass_nuxie.read_text(encoding="utf-8"), before_bytes)

            shared_out = root / "shared.json"
            stderr6 = io.StringIO()
            with contextlib.redirect_stderr(stderr6):
                rc_alias_out = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(loaded_nuxie),
                        "--scripts",
                        str(scripts_dir),
                        "--cpp-json",
                        str(shared_out),
                        "--nuxie-json",
                        str(shared_out),
                    ]
                )
            self.assertEqual(rc_alias_out, 2)
            self.assertIn("must not alias --nuxie-json", stderr6.getvalue())

            # 8. Saved `passes` metadata contradicting `runs` (e.g. `runs: 3` with
            #    only 1 pass recorded, or duplicate pass numbers) fails with exit 2.
            short_passes_json = root / "short_passes.json"
            short_passes_json.write_text(
                json.dumps(
                    {
                        "schema": 1,
                        "vm": "nuxie",
                        "runs": 3,
                        "meta": {"clock": "wall"},
                        "passes": [{"pass": 1, "over_max_load": False}],
                        "benches": {
                            "case": {
                                "status": "ok",
                                "median_ms": 2.0,
                                "pass_medians_ms": [1.0, 2.0, 2.0],
                            }
                        },
                    }
                ),
                encoding="utf-8",
            )
            stderr7 = io.StringIO()
            with contextlib.redirect_stderr(stderr7):
                rc_short_passes = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(short_passes_json),
                    ]
                )
            self.assertEqual(rc_short_passes, 2)
            self.assertIn("expected 3 to match 'runs'", stderr7.getvalue())

            # 9. Hard-linked `--cpp-json` / `--nuxie-json-in` and `--cpp-json` / `--nuxie-json`
            #    are rejected by inode check before overwriting either file.
            hardlink_in = root / "three_pass_hardlink.json"
            os.link(three_pass_nuxie, hardlink_in)
            stderr8 = io.StringIO()
            with contextlib.redirect_stderr(stderr8):
                rc_hl_in = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--nuxie-json-in",
                        str(three_pass_nuxie),
                        "--cpp-json",
                        str(hardlink_in),
                    ]
                )
            self.assertEqual(rc_hl_in, 2)
            self.assertIn("must not alias --nuxie-json-in", stderr8.getvalue())
            self.assertEqual(three_pass_nuxie.read_text(encoding="utf-8"), before_bytes)

            hl_out_a = root / "out_a.json"
            hl_out_b = root / "out_b.json"
            hl_out_a.write_text("{}", encoding="utf-8")
            os.link(hl_out_a, hl_out_b)
            stderr9 = io.StringIO()
            with contextlib.redirect_stderr(stderr9):
                rc_hl_out = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(loaded_nuxie),
                        "--scripts",
                        str(scripts_dir),
                        "--cpp-json",
                        str(hl_out_a),
                        "--nuxie-json",
                        str(hl_out_b),
                    ]
                )
            self.assertEqual(rc_hl_out, 2)
            self.assertIn("must not alias --nuxie-json", stderr9.getvalue())

            # 10. Live Nuxie runner returning wrong `runs` or `meta.clock` is rejected
            #     with exit 2 before exporting `--nuxie-json` or comparing.
            wrong_meta_nuxie = _write_executable(
                root / "wrong_meta_nuxie",
                f"""#!{sys.executable}
import json, sys
from pathlib import Path
args = sys.argv[1:]
json_path = Path(args[args.index("--json") + 1])
doc = {{
    "schema": 1,
    "vm": "nuxie",
    "runs": 1,
    "meta": {{"clock": "instructions"}},
    "passes": [{{"pass": 1, "over_max_load": False}}],
    "benches": {{"case": {{"status": "ok", "median_ms": 4.0, "pass_medians_ms": [4.0]}}}},
}}
json_path.write_text(json.dumps(doc), encoding="utf-8")
""",
            )
            rejected_nuxie_out = root / "rejected_nuxie.json"
            stderr10 = io.StringIO()
            with contextlib.redirect_stderr(stderr10):
                rc_wrong_live = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(wrong_meta_nuxie),
                        "--scripts",
                        str(scripts_dir),
                        "--runs",
                        "3",
                        "--nuxie-json",
                        str(rejected_nuxie_out),
                    ]
                )
            self.assertEqual(rc_wrong_live, 2)
            self.assertIn("expected 3", stderr10.getvalue())
            self.assertFalse(rejected_nuxie_out.exists())

            wrong_clock_nuxie = _write_executable(
                root / "wrong_clock_nuxie",
                f"""#!{sys.executable}
import json, sys
from pathlib import Path
args = sys.argv[1:]
json_path = Path(args[args.index("--json") + 1])
doc = {{
    "schema": 1,
    "vm": "nuxie",
    "runs": 1,
    "meta": {{"clock": "instructions"}},
    "passes": [{{"pass": 1, "over_max_load": False}}],
    "benches": {{"case": {{"status": "ok", "median_ms": 4.0, "pass_medians_ms": [4.0]}}}},
}}
json_path.write_text(json.dumps(doc), encoding="utf-8")
""",
            )
            stderr11 = io.StringIO()
            with contextlib.redirect_stderr(stderr11):
                rc_wrong_clock = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(wrong_clock_nuxie),
                        "--scripts",
                        str(scripts_dir),
                    ]
                )
            self.assertEqual(rc_wrong_clock, 2)
            self.assertIn("meta.clock='instructions'", stderr11.getvalue())

            # 11. Single-report script whose description changes between passes
            #     (`case A` on pass 1, `case B` on pass 2) is rejected as a mismatch.
            drifting_desc_cpp = _write_executable(
                root / "drifting_desc_cpp",
                f"""#!{sys.executable}
from pathlib import Path
marker = Path({str(root / "drift_p1")!r})
if not marker.exists():
    marker.write_text("1", encoding="utf-8")
    print("|><|case A|><|1.0||_||")
else:
    print("|><|case B|><|10.0||_||")
""",
            )
            drift_json = root / "drift.json"
            stdout4 = io.StringIO()
            with contextlib.redirect_stdout(stdout4):
                rc_drift = compare_cpp.main(
                    [
                        "--external-bin",
                        str(drifting_desc_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--runs",
                        "2",
                        "--cpp-only",
                        "--cpp-json",
                        str(drift_json),
                    ]
                )
            self.assertEqual(rc_drift, 1)
            drift_doc = json.loads(drift_json.read_text(encoding="utf-8"))
            self.assertEqual(drift_doc["benches"]["case"]["status"], "error")
            self.assertIn("bench set mismatch", drift_doc["benches"]["case"]["errors"][0])

            # 12. Single-report descriptions differing across VMs (`nuxie-workload`
            #     vs `cpp-workload`) are rejected as failed/invalid.
            other_desc_nuxie = _write_executable(
                root / "other_desc_nuxie",
                f"""#!{sys.executable}
import json, sys
from pathlib import Path
args = sys.argv[1:]
json_path = Path(args[args.index("--json") + 1])
doc = {{
    "schema": 1,
    "vm": "nuxie",
    "runs": 1,
    "meta": {{"clock": "wall"}},
    "passes": [{{"pass": 1, "over_max_load": False}}],
    "benches": {{
        "case": {{
            "status": "ok",
            "median_ms": 2.0,
            "pass_medians_ms": [2.0],
            "description": "nuxie-workload",
        }}
    }},
}}
json_path.write_text(json.dumps(doc), encoding="utf-8")
""",
            )
            cpp_other_desc = _write_executable(
                root / "cpp_other_desc",
                f"""#!{sys.executable}
print("|><|cpp-workload|><|1.0||_||")
""",
            )
            stdout5 = io.StringIO()
            with contextlib.redirect_stdout(stdout5):
                rc_desc_mismatch = compare_cpp.main(
                    [
                        "--external-bin",
                        str(cpp_other_desc),
                        "--nuxie-bin",
                        str(other_desc_nuxie),
                        "--scripts",
                        str(scripts_dir),
                    ]
                )
            self.assertEqual(rc_desc_mismatch, 1)
            self.assertIn("failed/invalid benches: ['case']", stdout5.getvalue())

            # 13. Output path aliasing a selected `.lua` script or runner binary is
            #     rejected with exit 2 before executing or overwriting the input.
            script_path = scripts_dir / "case.lua"
            orig_script = script_path.read_text(encoding="utf-8")
            stderr12 = io.StringIO()
            with contextlib.redirect_stderr(stderr12):
                rc_script_alias = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--cpp-only",
                        "--cpp-json",
                        str(script_path),
                    ]
                )
            self.assertEqual(rc_script_alias, 2)
            self.assertIn("must not alias script case", stderr12.getvalue())
            self.assertEqual(script_path.read_text(encoding="utf-8"), orig_script)

            stderr13 = io.StringIO()
            with contextlib.redirect_stderr(stderr13):
                rc_bin_alias = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--cpp-only",
                        "--cpp-json",
                        str(stub_cpp),
                    ]
                )
            self.assertEqual(rc_bin_alias, 2)
            self.assertIn("must not alias --external-bin", stderr13.getvalue())

            # 14. Output path aliasing an excluded `.lua` file (under `--filter` or
            #     `nuxie__*`) or an original upstream benchmark source file in default
            #     mode is rejected with exit 2 before merging, filtering, or running.
            excluded_script = scripts_dir / "excluded_other.lua"
            excluded_script.write_text("-- keep me\n", encoding="utf-8")
            stderr14 = io.StringIO()
            with contextlib.redirect_stderr(stderr14):
                rc_excl_alias = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "case",
                        "--cpp-only",
                        "--cpp-json",
                        str(excluded_script),
                    ]
                )
            self.assertEqual(rc_excl_alias, 2)
            self.assertIn("must not alias script excluded_other", stderr14.getvalue())
            self.assertEqual(
                excluded_script.read_text(encoding="utf-8"), "-- keep me\n"
            )

            bench_support = (
                compare_cpp.DEFAULT_MERGE_SCRIPT.parent
                / "upstream"
                / "bench_support.lua"
            )
            if bench_support.is_file():
                orig_support = bench_support.read_text(encoding="utf-8")
                stderr15 = io.StringIO()
                with contextlib.redirect_stderr(stderr15):
                    rc_upstream_alias = compare_cpp.main(
                        [
                            "--external-bin",
                            str(stub_cpp),
                            "--cpp-only",
                            "--cpp-json",
                            str(bench_support),
                        ]
                    )
                self.assertEqual(rc_upstream_alias, 2)
                self.assertIn(
                    "must not alias benchmark source upstream/bench_support.lua",
                    stderr15.getvalue(),
                )
                self.assertEqual(
                    bench_support.read_text(encoding="utf-8"), orig_support
                )

            # 15. Hanging live Nuxie runner times out cleanly (exit 1 + stderr)
            #     rather than blocking indefinitely, and external script errors are
            #     reported on stderr even without `--cpp-json`.
            hanging_nuxie = _write_executable(
                root / "hanging_nuxie",
                f"""#!{sys.executable}
import time
time.sleep(5)
""",
            )
            stderr16 = io.StringIO()
            with contextlib.redirect_stderr(stderr16):
                rc_hang = compare_cpp.main(
                    [
                        "--external-bin",
                        str(stub_cpp),
                        "--nuxie-bin",
                        str(hanging_nuxie),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "case",
                        "--timeout",
                        "0.2",
                    ]
                )
            self.assertEqual(rc_hang, 1)
            self.assertIn("nuxie runner timed out", stderr16.getvalue())

            failing_cpp = _write_executable(
                root / "failing_cpp",
                f"""#!{sys.executable}
import sys
sys.stderr.write("syntax boom\\n")
sys.exit(1)
""",
            )
            stdout6 = io.StringIO()
            stderr17 = io.StringIO()
            with contextlib.redirect_stdout(stdout6), contextlib.redirect_stderr(stderr17):
                rc_cpp_err = compare_cpp.main(
                    [
                        "--external-bin",
                        str(failing_cpp),
                        "--scripts",
                        str(scripts_dir),
                        "--filter",
                        "case",
                        "--cpp-only",
                    ]
                )
            self.assertEqual(rc_cpp_err, 1)
            self.assertIn("case: exit 1: syntax boom", stderr17.getvalue())

            # 16. Relative `--scripts` directory starting with `-` (e.g. `./-benches`)
            #     passes an absolute script path to the external CLI so it is not parsed
            #     as a CLI option.
            dash_dir = root / "-benches"
            dash_dir.mkdir()
            (dash_dir / "-case.lua").write_text("-- dash\n", encoding="utf-8")
            no_flag_cpp = _write_executable(
                root / "no_flag_cpp",
                f"""#!{sys.executable}
import sys
arg = sys.argv[-1]
assert not arg.startswith("-"), f"script path parsed as flag: {{arg}}"
print("|><|dash|><|1.0||_||")
""",
            )
            old_cwd = os.getcwd()
            os.chdir(root)
            try:
                stdout7 = io.StringIO()
                with contextlib.redirect_stdout(stdout7):
                    rc_dash = compare_cpp.main(
                        [
                            "--external-bin",
                            str(no_flag_cpp),
                            "--scripts",
                            "./-benches",
                            "--cpp-only",
                        ]
                    )
                self.assertEqual(rc_dash, 0)
                self.assertIn("1 benches, 1 ok", stdout7.getvalue())
            finally:
                os.chdir(old_cwd)


if __name__ == "__main__":
    unittest.main()
