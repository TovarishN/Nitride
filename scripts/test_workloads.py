"""The generated sources keep the shapes the benchmarks edit."""
import unittest
from workloads import damaged, generated, grammar


class WorkloadTests(unittest.TestCase):
    def test_sources_reach_their_size_and_balance(self):
        for make in (generated, grammar):
            source = make(64 << 10)
            self.assertGreaterEqual(len(source), 64 << 10)
            self.assertEqual(source.count("{"), source.count("}"))

    def test_each_damage_changes_what_it_names(self):
        source = generated(16 << 10)
        self.assertEqual(len(damaged(source, "one")), len(source) - 1)
        self.assertEqual(damaged(source, "dense").count("return x;"), 0)
        self.assertIn("@ " * 64, damaged(source, "junk"))
        self.assertLess(len(damaged(source, "truncated")), len(source))
        self.assertEqual(len(damaged(grammar(16 << 10), "one")), len(grammar(16 << 10)) - 1)


if __name__ == "__main__":
    unittest.main()
