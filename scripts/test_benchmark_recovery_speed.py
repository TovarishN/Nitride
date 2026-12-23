"""Recovery performance reports must reject changed logical work."""
from pathlib import Path
import sys
import tempfile
import unittest
from unittest.mock import patch

sys.path.insert(0, str(Path(__file__).resolve().parent))
import benchmark_recovery_speed as benchmark
from benchmark_recovery_speed import assess_work


class WorkGate(unittest.TestCase):
    def test_identical_deterministic_work_passes(self):
        result = assess_work([100, 100], [100, 100])
        self.assertTrue(result['passed'])
        self.assertEqual(result['policy'], 'exact')

    def test_changed_deterministic_work_is_rejected(self):
        for candidate in [[101, 101], [100, 101], [200, 200]]:
            with self.subTest(candidate=candidate):
                self.assertFalse(assess_work([100, 100], candidate)['passed'])

    def test_existing_baseline_variation_has_explicit_bounds(self):
        result = assess_work([100, 104], [99, 105])
        self.assertTrue(result['passed'])
        self.assertEqual(result['policy'], 'bounded baseline variation')
        self.assertEqual(result['allowed_range'], [96, 108])

    def test_disjoint_or_excessive_work_changes_are_rejected(self):
        for candidate in [[96, 99], [105, 108], [101, 120], [200, 208]]:
            with self.subTest(candidate=candidate):
                self.assertFalse(assess_work([100, 104], candidate)['passed'])


class Measurement(unittest.TestCase):
    def test_paired_rounds_alternate_and_check_the_warmup(self):
        baseline = {"id": "baseline"}
        candidate = {"id": "candidate"}
        calls = []

        def observe(binary, mode, path):
            calls.append(binary["id"])
            return {"source_bytes": path.stat().st_size, "elapsed_ns": 10,
                    "fingerprint": "other" if len(calls) == 2 else "same", "nodes": 42,
                    "diagnostics": 1, "fallbacks": 0, "work": 100}

        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            path = root / "input.engine"
            path.write_bytes(b"synthetic fixture")
            with patch.object(benchmark, "ROOT", root), patch.object(benchmark, "observe", observe):
                row = benchmark.measure({"baseline": baseline, "candidate": candidate}, path,
                                        "recover", 3)

        self.assertEqual(calls, ["baseline", "candidate", "candidate", "baseline",
                                 "baseline", "candidate", "candidate", "baseline"])
        self.assertEqual(len(row["samples"]["baseline"]), 3)
        self.assertEqual(row["mismatches"][0]["round"], -1)
        self.assertEqual(len(row["mismatches"]), 1)
        self.assertTrue(row["work_assessment"]["passed"])


if __name__ == '__main__':
    unittest.main()
