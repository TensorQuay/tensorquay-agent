"""DEP-U-009: every script here can be started, or imported, by itself.

Each is imported in a Python of its own. In one shared process a circle of imports stays hidden: whichever module comes
first decides whether it closes. On 28 Dec 2026 the whole collection of unit tests passed while eight scripts, the
soak and the performance measurements among them, ended with an ImportError as soon as a person started them.
"""

import subprocess
import sys
import unittest
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent


def starts(name):
    """The last line of what went wrong when `name` is imported alone, or None."""
    done = subprocess.run([sys.executable, "-B", "-c", "import " + name], cwd=HERE, capture_output=True, text=True,
                          timeout=120)
    return None if done.returncode == 0 else (done.stderr.strip().splitlines() or ["no words"])[-1]


class ScriptsStart(unittest.TestCase):
    def test_every_script_is_imported_alone(self):
        names = sorted(path.stem for path in HERE.glob("*.py"))
        self.assertIn("soak_stack", names)
        with ThreadPoolExecutor(4) as pool:
            failed = {name: words for name, words in zip(names, pool.map(starts, names)) if words}
        self.assertEqual(failed, {})


if __name__ == "__main__":
    unittest.main()
