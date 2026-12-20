import json
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest

class RegressionTests(unittest.TestCase):
    def test_gate(self):
        sample = dict(file="/tmp/tests/a.xlsx", formula_cells=4, mismatches=1,
                      volatile=0, not_excel=0, error=None)
        def run(old, new):
            with tempfile.TemporaryDirectory() as folder:
                inputs = []
                for index, files in enumerate([old, new]):
                    path = Path(folder, str(index))
                    path.write_text(json.dumps(dict(files=files, formula_cells=4, mismatches=1)))
                    inputs.append(path)
                return subprocess.run([sys.executable, Path(__file__).with_name("compat_diff.py"),
                                       *inputs, "test", "--check"], capture_output=True).returncode
        for change in [dict(error="bad"), dict(formula_cells=3), dict(mismatches=2)]:
            self.assertEqual(run([sample], [dict(sample, **change)]), 1)
        self.assertEqual(run([sample], []), 1)
        self.assertEqual(run([sample], [dict(sample, mismatches=2, volatile=1)]), 0)
        self.assertEqual(run([sample], [dict(sample, mismatches=2, not_excel=1)]), 0)
        self.assertEqual(run([sample], [sample]), 0)
        self.assertEqual(run([sample], [dict(sample, error="60초 안에 끝나지 않았습니다")]), 0)

if __name__ == "__main__":
    unittest.main()
