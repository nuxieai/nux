import contextlib
import importlib.util
import io
import pathlib
import tempfile
import unittest


REPO_ROOT = pathlib.Path(__file__).resolve().parents[1]
SCRIPT_PATH = REPO_ROOT / "tools/check-nux-engine-perf-gate.py"


def load_module():
    spec = importlib.util.spec_from_file_location("check_nux_engine_perf_gate", SCRIPT_PATH)
    assert spec is not None and spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class NuxEnginePerfGateTests(unittest.TestCase):
    def setUp(self) -> None:
        self.gate = load_module()

    def test_parses_valid_bench_result_line(self) -> None:
        sample = (
            "running 1 test\n"
            "BENCH_RESULT swap_1000_us=261.4 idle_5000_us=0.023 "
            "xform_2000_us=16.2 skin_10k_4bone_us=13.4\n"
            "test scene::tests::bench_hot_loops ... ok\n"
        )
        metrics = self.gate.parse_bench_results(sample)
        self.assertAlmostEqual(metrics["swap_1000_us"], 261.4)
        self.assertAlmostEqual(metrics["idle_5000_us"], 0.023)
        self.assertAlmostEqual(metrics["xform_2000_us"], 16.2)
        self.assertAlmostEqual(metrics["skin_10k_4bone_us"], 13.4)
        self.assertEqual(self.gate.check_ceilings(metrics), [])

    def test_rejects_missing_or_duplicate_bench_result(self) -> None:
        with self.assertRaisesRegex(self.gate.PerfGateError, "no BENCH_RESULT"):
            self.gate.parse_bench_results("test ok\n")
        dup = (
            "BENCH_RESULT swap_1000_us=1.0 idle_5000_us=0.1 xform_2000_us=1.0 skin_10k_4bone_us=1.0\n"
            "BENCH_RESULT swap_1000_us=2.0 idle_5000_us=0.1 xform_2000_us=1.0 skin_10k_4bone_us=1.0\n"
        )
        with self.assertRaisesRegex(self.gate.PerfGateError, "expected exactly 1"):
            self.gate.parse_bench_results(dup)

    def test_rejects_negative_or_non_finite_values(self) -> None:
        for bad in ("swap_1000_us=-1.0", "swap_1000_us=nan", "swap_1000_us=inf"):
            with self.subTest(bad=bad):
                with self.assertRaises(self.gate.PerfGateError):
                    self.gate.parse_bench_results(f"BENCH_RESULT {bad}\n")

    def test_reports_ceiling_violations_and_missing_metrics(self) -> None:
        violations = self.gate.check_ceilings(
            {
                "swap_1000_us": 2000.0,  # strict < ceiling
                "idle_5000_us": 6.5,
                "xform_2000_us": 199.9,
            }
        )
        self.assertEqual(len(violations), 3)
        self.assertTrue(any("swap_1000_us" in v for v in violations))
        self.assertTrue(any("idle_5000_us" in v for v in violations))
        self.assertTrue(any("skin_10k_4bone_us" in v for v in violations))

    def test_cli_input_pass_and_fail(self) -> None:
        with tempfile.TemporaryDirectory() as tmpdir:
            ok_file = pathlib.Path(tmpdir) / "ok.txt"
            ok_file.write_text(
                "BENCH_RESULT swap_1000_us=250.0 idle_5000_us=0.05 "
                "xform_2000_us=20.0 skin_10k_4bone_us=15.0\n",
                encoding="utf-8",
            )
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                rc = self.gate.main(["--input", str(ok_file)])
            self.assertEqual(rc, 0)
            self.assertIn("[OK,", out.getvalue())
            self.assertEqual(err.getvalue(), "")

            bad_file = pathlib.Path(tmpdir) / "bad.txt"
            bad_file.write_text(
                "BENCH_RESULT swap_1000_us=2500.0 idle_5000_us=0.05 "
                "xform_2000_us=20.0 skin_10k_4bone_us=15.0\n",
                encoding="utf-8",
            )
            out, err = io.StringIO(), io.StringIO()
            with contextlib.redirect_stdout(out), contextlib.redirect_stderr(err):
                rc = self.gate.main(["--input", str(bad_file)])
            self.assertEqual(rc, 1)
            self.assertIn("2500.000 us >= 2000.000 us [FAIL", out.getvalue())
            self.assertIn("exceeds ceiling", err.getvalue())


if __name__ == "__main__":
    unittest.main()
