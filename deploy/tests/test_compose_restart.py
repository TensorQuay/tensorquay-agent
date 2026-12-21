"""DEP-U-008: the database, the gateway and web start again by themselves after the first start, each with a bounded
log, and the installer's first start alone is never retried (the database-stops design, D1 to D3)."""
import re
import unittest
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
DOCKER = ROOT / "deploy" / "compose" / "docker.yml"
FIRST_START = ROOT / "deploy" / "compose" / "first-start.yml"
GUIDE = ROOT / "deploy" / "README.md"


def services(path):
    """Each service's own lines in a compose file, by name (the files are plain block YAML, two spaces a level)."""
    found, name, inside = {}, None, False
    for line in path.read_text().splitlines():
        if not line.strip() or line.lstrip().startswith("#"):
            continue
        if not line.startswith(" "):
            inside, name = line == "services:", None
            continue
        if not inside:
            continue
        if re.match(r"^  [a-z][a-z0-9-]*:$", line):
            name = line.strip()[:-1]
            found[name] = []
        elif name is not None:
            found[name].append(line)
    return found


def value(lines, key):
    """A service's own top-level `key: value`, or None."""
    for line in lines:
        if line.startswith("    " + key + ":") and not line.startswith("     "):
            return line.split(":", 1)[1].strip()
    return None


def block(lines, key):
    """A service's nested `key:` block, as its lines without the key's own indent."""
    out, inside = [], False
    for line in lines:
        if line.startswith("    ") and not line.startswith("     "):
            inside = line == "    " + key + ":"
            continue
        if inside:
            out.append(line[6:])
    return out


class ComposeRestart(unittest.TestCase):
    # TEST: DEP-U-008
    def test_the_three_services_start_again_by_themselves_with_bounded_logs(self):
        found = services(DOCKER)
        self.assertEqual(set(found), {"postgres", "gateway", "web"}, found.keys())
        for name, lines in found.items():
            with self.subTest(service=name):
                # A person's own `docker compose stop` still stops them for good.
                self.assertEqual(value(lines, "restart"), "unless-stopped")
                self.assertEqual(block(lines, "logging"), [
                    "driver: local", "options:", '  max-size: "10m"', '  max-file: "5"'])

    # TEST: DEP-U-008
    def test_the_first_start_file_turns_retries_off_for_the_database_and_the_gateway_only(self):
        found = services(FIRST_START)
        self.assertEqual(set(found), {"postgres", "gateway"}, found.keys())
        for name, lines in found.items():
            with self.subTest(service=name):
                self.assertEqual(lines, ['    restart: "no"'])

    # TEST: DEP-U-008
    def test_the_guide_never_names_the_first_start_file(self):
        self.assertIn("-f deploy/compose/docker.yml up -d --no-build --wait", GUIDE.read_text())
        self.assertNotIn("first-start.yml", GUIDE.read_text())


if __name__ == "__main__":
    unittest.main()
