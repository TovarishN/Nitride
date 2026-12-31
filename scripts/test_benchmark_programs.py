import json
from pathlib import Path
import tempfile
import unittest
from scripts import benchmark_programs as benchmark

class ProgramBenchmarkTests(unittest.TestCase):
    def test_explicit_order_and_equal_workload_size(self):
        for count in (1,8):
            with tempfile.TemporaryDirectory() as name:
                root = Path(name)
                paths, parts = benchmark.fixture(root,65536,count)
                self.assertEqual(json.loads((root/'nitride.program.json').read_text())['files'],[p.name for p in paths])
                self.assertEqual([p.read_text() for p in paths],parts)
                self.assertGreaterEqual(sum(map(len,parts)),65536)
                self.assertLess(sum(map(len,parts)),65536+count*100)

    def test_independent_control_has_no_program_manifest(self):
        with tempfile.TemporaryDirectory() as name:
            root = Path(name)
            benchmark.fixture(root,65536,1,grouped=False)
            self.assertFalse((root/'nitride.program.json').exists())

    def test_edit_scenarios_change_only_the_intended_declaration(self):
        source = 'let shared : Scalar = 1;\nshared + 2;\n'
        self.assertEqual(benchmark.scenario(source,'literal'),('let shared : Scalar = 2;\nshared + 2;\n',False))
        self.assertIn('let changed',benchmark.scenario(source,'rename')[0])
        self.assertIn('shared : Time',benchmark.scenario(source,'type')[0])
        self.assertIn('let shared : Time = duration(1);\nshared + 2;',benchmark.scenario(source,'shadow')[0])

if __name__ == '__main__':
    unittest.main()
