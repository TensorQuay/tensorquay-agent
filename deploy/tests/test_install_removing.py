"""INST-U-015: the install guide's "Removing an installation" removes the one installation whose Compose project a
person names, and nothing of another's. Its names are read from Docker's labels, never made from the project name: by
hand, a project's containers and networks can be named otherwise (on one host a project tqa-review had the gateway
tqa-gateway), and a removal made from a pattern would name another installation's. The guide's lines run here as a
person pastes them, against a scripted Docker with two such installations."""
import json
import os
from pathlib import Path
import re
import shutil
import subprocess
import sys
import tempfile
import unittest

ROOT = Path(__file__).resolve().parents[2]
GUIDE = ROOT / "deploy" / "README.md"

# A scripted `docker`: the containers and networks of two installations in state.json, the commands it was given in
# calls.json. It answers ps, inspect, network ls with --filter (label=K=V, network=N, name=substring) and -q or
# --format; rm -f, network rm and `compose -p P down --volumes` remove what they name; run is only recorded.
FAKE_DOCKER = r'''#!/usr/bin/env python3
import json, os, re, sys
here = os.environ["FAKE_DOCKER_DIR"]
state = json.load(open(os.path.join(here, "state.json")))
calls = json.load(open(os.path.join(here, "calls.json")))
args = sys.argv[1:]
calls.append(args)
json.dump(calls, open(os.path.join(here, "calls.json"), "w"))


def render(form, item):
    form = form.replace("\\t", "\t")
    if "range .Mounts" in form:
        return mounts(form, item.get("mounts", []))
    form = re.sub(r'\{\{\s*index \.Config\.Labels "([^"]+)"\s*\}\}', lambda m: item["labels"].get(m.group(1), ""), form)
    form = re.sub(r'\{\{\s*\.Label "([^"]+)"\s*\}\}', lambda m: item["labels"].get(m.group(1), ""), form)
    fields = (("Names", item["name"]), ("Name", item["name"]), ("ID", item["name"]), ("State", item.get("state", "")))
    for key, value in fields:
        form = re.sub(r"\{\{\s*\." + key + r"\s*\}\}", value, form)
    return form


def mounts(form, binds):
    """Go's template over .Mounts, for the shapes a guide can use: {{range .Mounts}}{{if COND}}{{OUT}}{{end}}{{end}}
    with COND `eq .Source .Destination`, optionally `and (...) (ne .Destination "PATH")`, and OUT `.Source` or
    `println .Source`. Anything else fails, so the case never passes on a template it doesn't read."""
    found = re.fullmatch(r'\{\{\s*range \.Mounts\s*\}\}\{\{\s*if (.+?)\s*\}\}\{\{\s*(println )?\.Source\s*\}\}'
                         r'\{\{\s*end\s*\}\}\{\{\s*end\s*\}\}', form.strip())
    if not found:
        sys.exit("fake docker: a Mounts template it doesn't read: " + form)
    condition, newline = found.group(1).strip(), bool(found.group(2))
    same = r"eq \.Source \.Destination"
    plain = re.fullmatch(same, condition)
    but = re.fullmatch(r'and \(' + same + r'\) \(ne \.Destination "([^"]+)"\)', condition)
    if not plain and not but:
        sys.exit("fake docker: a Mounts condition it doesn't read: " + condition)
    out = ""
    for bind in binds:
        if bind["Source"] == bind["Destination"] and not (but and bind["Destination"] == but.group(1)):
            out += bind["Source"] + ("\n" if newline else "")
    return out


def matches(item, filters):
    for kind, value in filters:
        if kind == "label":
            key, _, wanted = value.partition("=")
            if key not in item["labels"] or (wanted and item["labels"][key] != wanted):
                return False
        elif kind == "network" and value not in item.get("networks", []):
            return False
        elif kind == "name" and value not in item["name"]:
            return False
    return True


def listing(items, rest):
    filters, form, quiet = [], None, False
    i = 0
    while i < len(rest):
        if rest[i] == "--filter":
            filters.append(tuple(rest[i + 1].split("=", 1))); i += 2
        elif rest[i] == "--format":
            form = rest[i + 1]; i += 2
        elif rest[i] in ("-q", "-aq", "-qa"):
            quiet = True; i += 1
        elif rest[i] == "-a":
            i += 1
        else:
            sys.exit("fake docker: unknown option " + rest[i])
    if rest and any(r in ("-aq", "-qa") for r in rest):
        quiet = True
    for item in items:
        if matches(item, filters):
            print(item["name"] if quiet or form is None else render(form, item))


def save():
    json.dump(state, open(os.path.join(here, "state.json"), "w"))


if args[:1] == ["ps"]:
    listing(state["containers"], args[1:])
elif args[:2] == ["network", "ls"]:
    listing(state["networks"], args[2:])
elif args[:1] == ["inspect"]:
    form = args[args.index("-f") + 1]
    for name in args[args.index("-f") + 2:]:
        if not name:
            sys.exit("invalid container name or ID: value is empty")  # the real engine's words for an empty name
        found = [c for c in state["containers"] if c["name"] == name]
        if not found:
            sys.exit("Error: No such object: " + name)
        print(render(form, found[0]))
elif args[:2] == ["rm", "-f"]:
    state["containers"] = [c for c in state["containers"] if c["name"] not in args[2:]]
    save()
elif args[:2] == ["network", "rm"]:
    # As the engine: a network that a container is still on stays (as one listed busy once does).
    attached = {name for c in state["containers"] for name in c.get("networks", [])}
    busy = [name for name in args[2:] if name in state.get("busy_once", []) or name in attached]
    state["busy_once"] = [name for name in state.get("busy_once", []) if name not in busy]
    state["networks"] = [n for n in state["networks"] if n["name"] not in args[2:] or n["name"] in busy]
    save()
    if busy:
        sys.exit("Error response from daemon: error while removing network: network {} has active endpoints"
                 .format(busy[0]))
elif args[:1] == ["compose"] and "down" in args:
    project = args[args.index("-p") + 1]
    own = lambda item: item["labels"].get("com.docker.compose.project") == project
    state["containers"] = [c for c in state["containers"] if not own(c)]
    state["networks"] = [n for n in state["networks"] if not own(n)]
    save()
elif args[:1] == ["run"]:
    pass
else:
    sys.exit("fake docker: unknown command " + " ".join(args))
'''


RM_GUARD = r'''#!/bin/sh
for path in "$@"; do
  case "$path" in -*) continue ;; esac
  case "$(realpath -m -- "$path")/" in {allowed}/*) ;; *) echo "rm guard: refused $path" >&2; exit 97 ;; esac
done
exec /bin/rm "$@"
'''


def container(name, project="", env_file="", service="", networks=(), instance=""):
    labels = {}
    if project:
        labels.update({"com.docker.compose.project": project, "com.docker.compose.service": service,
                       "com.docker.compose.project.environment_file": env_file})
    if instance:
        labels["tqa.instance"] = instance
    return {"name": name, "state": "running", "labels": labels, "networks": list(networks)}


def network(name, project="", key="", instance=""):
    labels = {"com.docker.compose.project": project, "com.docker.compose.network": key} if project else {}
    if instance:
        labels["tqa.instance"] = instance
    return {"name": name, "labels": labels}


def section(guide, heading):
    start = guide.index(heading)
    end = guide.find("\n### ", start + len(heading))
    return guide[start:end if end != -1 else len(guide)]


def shell_blocks(text):
    return re.findall(r"```sh\n(.*?)```", text, re.S)


class RemovingAnInstallation(unittest.TestCase):
    def setUp(self):
        self.fresh()
        self.guide = GUIDE.read_text()

    def fresh(self):
        """A folder of its own for each run of the guide."""
        self.dir = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.dir, True)

    def removing(self):
        self.assertIn("### Removing an installation", self.guide, "the guide has no section on removing")
        return section(self.guide, "### Removing an installation")

    def world(self, env_label=None, chosen=None, storage=None, busy=(), socket="/var/run/docker.sock",
              extra_bind=None):
        """Two installations. The chosen one, project tqa, was made by hand with names that don't follow the
        pattern; the other, project tqa-review, has the names a pattern would make for tqa."""
        chosen, other = chosen or self.dir / "chosen", self.dir / "other"
        for folder in (chosen, other):
            (folder / "storage").mkdir(parents=True)
            (folder / "storage" / ".keep").write_text("")
        # The chosen folder's compose.env is gone: the guide must not need it. It also holds a file of the person's.
        (chosen / "notes.txt").write_text("not the installation's\n")
        (other / "compose.env").write_text("COMPOSE_PROJECT_NAME=tqa-review\n")
        chosen_env, other_env = str(chosen / "compose.env"), str(other / "compose.env")
        chosen_env = chosen_env if env_label is None else env_label.format(chosen=chosen, other=other)
        state = {
            "busy_once": list(busy),
            "containers": [
                container("tqa-gateway-x1", "tqa", chosen_env, "gateway", ["tqa_control", "own-sbx"]),
                container("tqa-postgres-1", "tqa", chosen_env, "postgres", ["tqa_control"]),
                container("tqa-web-1", "tqa", chosen_env, "web", ["tqa_web"]),
                container("tqa-fake-model-x1", networks=["tqa_control"]),
                container("tqa-sbx-aa", networks=["tqa-sbx-n1"], instance="own-sbx"),
                # A microVM sandbox is labelled with its network's name, the gateway's own -vm network.
                container("tqa-vm-aa", networks=["own-sbx-vm"], instance="own-sbx-vm"),
                container("tqa-gateway", "tqa-review", other_env, "gateway", ["tqa-review_control"]),
                container("tqa-review-postgres-1", "tqa-review", other_env, "postgres", ["tqa-review_control"]),
                container("tqa-fake-model", networks=["tqa-review_control"]),
                container("tqa-sbx-bb", networks=["tqa-sbx-n2"], instance="tqa-sandboxes"),
                container("tqa-vm-bb", networks=["tqa-sandboxes-vm"], instance="tqa-sandboxes-vm"),
                # Another product's Compose project on the same host: no gateway of ours.
                container("shop-db-1", "shop", str(self.dir / "shop" / ".env"), "db", ["shop_default"]),
            ],
            "networks": [
                network("tqa_control", "tqa", "control"), network("tqa_web", "tqa", "web"),
                network("own-sbx", "tqa", "sandboxes", "own-sbx"), network("tqa-sbx-n1", instance="own-sbx"),
                # The microVM network the gateway makes beside Docker's carries the sandboxes' label, not a project.
                network("own-sbx-vm", instance="own-sbx"),
                network("tqa-review_control", "tqa-review", "control"),
                network("tqa-sandboxes", "tqa-review", "sandboxes", "tqa-sandboxes"),
                network("tqa-sbx-n2", instance="tqa-sandboxes"), network("tqa-sandboxes-vm", instance="tqa-sandboxes"),
                network("shop_default", "shop", "default"),
            ],
        }
        # The gateway's binds as docker.yml makes them: storage at the same path on both sides, the install files, and
        # the engine's socket, which on an ordinary Docker is the same path on both sides too.
        store = str(storage or chosen / "storage")
        state["containers"][0]["mounts"] = [
            {"Source": store, "Destination": store},
            {"Source": str(chosen / "gateway.toml"), "Destination": "/etc/tqa/gateway.toml"},
            {"Source": str(chosen / "models.toml"), "Destination": "/etc/tqa/models.toml"},
            {"Source": str(chosen / "install.key"), "Destination": "/run/secrets/install.key"},
            {"Source": str(chosen / "secrets.toml"), "Destination": "/run/secrets/secrets.toml"},
            {"Source": socket, "Destination": "/var/run/docker.sock"},
        ] + ([{"Source": extra_bind, "Destination": extra_bind}] if extra_bind else [])
        return chosen, other, state

    def run_guide(self, name, blocks=None, home=None, order=None, **world):
        """The section's blocks (all, or the first `blocks`) pasted into one open shell, as a person does: a plain bash
        reading them on stdin, without -e, so a block must stop itself."""
        chosen, other, state = self.world(**world)
        fake = self.dir / "bin"
        fake.mkdir()
        (fake / "docker").write_text(FAKE_DOCKER)
        (fake / "docker").chmod(0o755)
        # A guard, never the real thing outside this case's folder: a wrong guide must not reach / or a real home.
        (fake / "rm").write_text(RM_GUARD.format(allowed=self.dir))
        (fake / "rm").chmod(0o755)
        (self.dir / "state.json").write_text(json.dumps(state))
        (self.dir / "calls.json").write_text("[]")
        found = shell_blocks(self.removing())
        script = "\n".join(found if blocks is None else found[:blocks])
        if order is not None:
            script = "\n".join(found[i] for i in order)
        settings = re.findall(r"^\s*TQA_NAME=\S*", script, re.M)
        self.assertEqual(len(settings), 1, "one thing to set, the project name: " + repr(settings))
        script = script.replace(settings[0], settings[0].split("TQA_NAME=")[0] + "TQA_NAME=" + name)
        home = home or self.dir / "home"
        home.mkdir(parents=True, exist_ok=True)
        env = dict(os.environ, PATH=str(fake) + os.pathsep + os.environ["PATH"], FAKE_DOCKER_DIR=str(self.dir),
                   HOME=str(home))
        done = subprocess.run(["bash"], input=script + "\n", env=env, capture_output=True, text=True, timeout=60)
        # The guard only keeps a wrong guide inside this folder: a refusal is the guide's error, never a pass.
        self.assertNotIn("rm guard: refused", done.stderr)
        left = json.loads((self.dir / "state.json").read_text())
        calls = json.loads((self.dir / "calls.json").read_text())
        return done, chosen, other, left, calls

    def test_only_the_named_installation_goes_and_nothing_of_another(self):
        done, chosen, other, left, calls = self.run_guide("tqa")
        self.assertEqual(done.returncode, 0, done.stderr)
        self.assertEqual(sorted(c["name"] for c in left["containers"]),
                         ["shop-db-1", "tqa-fake-model", "tqa-gateway", "tqa-review-postgres-1", "tqa-sbx-bb",
                          "tqa-vm-bb"])
        self.assertEqual(sorted(n["name"] for n in left["networks"]),
                         ["shop_default", "tqa-review_control", "tqa-sandboxes", "tqa-sandboxes-vm", "tqa-sbx-n2"])
        self.assertFalse(chosen.exists(), "the chosen folder stays")
        self.assertTrue((other / "storage" / ".keep").exists(), "another installation's folder was touched")
        runs = [call for call in calls if call[:1] == ["run"]]
        self.assertEqual(len(runs), 1, calls)
        self.assertIn("type=bind,source={},target=/install".format(chosen), runs[0])
        self.assertEqual(runs[0][-3:], ["rm", "-rf", "/install/storage"])

    def test_the_gateway_goes_first_and_the_sandboxes_label_is_read_before_down(self):
        done, _, _, _, calls = self.run_guide("tqa")
        self.assertEqual(done.returncode, 0, done.stderr)
        changes = [" ".join(call) for call in calls if call[:1] in (["rm"], ["compose"], ["run"])
                   or call[:2] == ["network", "rm"]]
        self.assertTrue(changes[0].startswith("rm -f") and "tqa-gateway-x1" in changes[0], changes)
        down = next(i for i, call in enumerate(calls) if call[:1] == ["compose"])
        label_read = next(i for i, call in enumerate(calls) if call[:2] == ["network", "ls"]
                          and "label=com.docker.compose.network=sandboxes" in call)
        self.assertLess(label_read, down)
        order = [change.split()[0] + " " + change.split()[1] for change in changes]
        self.assertEqual(order[-2:], ["network rm", "run --rm"], changes)

    def assert_nothing_removed(self, label, done, chosen, other, calls):
        removals = [call for call in calls
                    if call[:1] in (["rm"], ["compose"], ["run"]) or call[:2] == ["network", "rm"]]
        self.assertFalse(removals, "{}: {}".format(label, done.stderr))
        self.assertTrue(chosen.exists() and other.exists(), label)

    def test_a_name_with_no_installation_stops_before_any_removal(self):
        # Pasted into an open shell without -e: the lines after a failed check would go on.
        done, chosen, other, _, calls = self.run_guide("nobody")
        self.assert_nothing_removed("nobody", done, chosen, other, calls)

    def test_a_name_with_no_installation_says_only_the_guide_s_sentence(self):
        # The engine's own error for the empty name it was given isn't for the person to read (INST-U-015).
        done, _, _, _, _ = self.run_guide("nobody", blocks=2)
        self.assertEqual(done.stderr, "No gateway of an installation named nobody: nothing removed.\n")

    def test_another_product_s_compose_project_is_never_removed(self):
        done, chosen, other, left, calls = self.run_guide("shop")
        self.assert_nothing_removed("shop", done, chosen, other, calls)
        self.assertIn("shop-db-1", [c["name"] for c in left["containers"]])

    def test_a_folder_label_that_is_not_one_absolute_path_stops_before_any_removal(self):
        for label in ("", "{chosen}/compose.env,{other}/compose.env", "compose.env"):
            with self.subTest(label):
                self.fresh()
                done, chosen, other, left, calls = self.run_guide("tqa", env_label=label)
                self.assert_nothing_removed(repr(label), done, chosen, other, calls)

    def test_the_folder_goes_only_in_its_own_last_block_after_a_listing(self):
        found = shell_blocks(self.removing())
        self.assertIn('rm -rf "${TQA_INSTALL_DIR:?}"', found[-1])
        self.assertFalse([block for block in found[:-1] if re.search(r"rm -rf \"?\$\{?TQA_INSTALL_DIR", block)])
        # A folder that holds something else too: the blocks before it leave the folder, and list what is in it.
        done, chosen, _, _, _ = self.run_guide("tqa", blocks=len(found) - 1)
        self.assertTrue((chosen / "notes.txt").exists(), done.stderr)
        self.assertIn("notes.txt", done.stdout)

    def test_the_folder_s_block_refuses_a_folder_that_holds_the_home_folder(self):
        # The home folder itself, its parent, a link to it, and /: one rule, by real paths.
        for label in ("home", "parent", "link", "root"):
            with self.subTest(label):
                self.fresh()
                home = self.dir / "people" / "someone"
                home.mkdir(parents=True)
                (home / "mine.txt").write_text("a person's file\n")
                if label == "link":
                    (self.dir / "link").symlink_to(home)
                chosen = {"home": home, "parent": self.dir / "people", "link": self.dir / "link"}.get(label)
                done, _, other, _, _ = self.run_guide(
                    "tqa", home=home, chosen=chosen, env_label="/compose.env" if label == "root" else None)
                self.assertTrue((home / "mine.txt").exists(), done.stderr)
                self.assertTrue(other.exists(), done.stderr)
                self.assertIn("Not removing", done.stderr)

    def test_the_removal_block_can_be_pasted_again_after_it_stopped(self):
        # A sandbox network still in use: `network rm` fails and the block stops, the gateway already gone. The same
        # block again goes on from what the check found, and finishes.
        done, chosen, other, left, calls = self.run_guide("tqa", order=[0, 1, 2, 2, 3], busy=["tqa-sbx-n1"])
        self.assertNotIn("No gateway of an installation", done.stderr)
        self.assertFalse([n for n in left["networks"] if n["name"] in ("tqa-sbx-n1", "own-sbx", "tqa_control")])
        self.assertEqual(sum(1 for call in calls if call[:1] == ["run"]), 1, calls)
        self.assertFalse(chosen.exists(), done.stderr)
        self.assertTrue(other.exists())

    SOCKETS = (("default socket", "/var/run/docker.sock"), ("rootless socket", "/run/user/1001/docker.sock"))

    def test_storage_kept_elsewhere_stays_and_is_named(self):
        for label, socket in self.SOCKETS:
            with self.subTest(label):
                self.fresh()
                elsewhere = self.dir / "elsewhere"
                (elsewhere / "workspaces").mkdir(parents=True)
                (elsewhere / "workspaces" / "file.txt").write_text("a workspace's file\n")
                done, chosen, _, _, calls = self.run_guide("tqa", storage=elsewhere, socket=socket)
                self.assertTrue((elsewhere / "workspaces" / "file.txt").exists(), done.stderr)
                said = " ".join((done.stdout + done.stderr).split())
                self.assertIn("Its storage folder {} stays: it is yours to remove".format(elsewhere), said)
                for call in calls:
                    self.assertNotIn(str(elsewhere), " ".join(call), call)

    def test_storage_in_the_folder_names_no_folder_that_stays(self):
        for label, socket in self.SOCKETS:
            with self.subTest(label):
                self.fresh()
                done, chosen, _, _, _ = self.run_guide("tqa", socket=socket)
                self.assertNotIn("stays", done.stdout + done.stderr)
                self.assertFalse(chosen.exists(), done.stderr)

    def test_two_folders_at_their_own_path_stop_before_any_removal(self):
        # Not exactly one storage folder (a bind added by hand at its own path): which one is the storage is unknown.
        done, chosen, other, _, calls = self.run_guide("tqa", extra_bind=str(self.dir / "extra"))
        self.assert_nothing_removed("two folders", done, chosen, other, calls)
        self.assertIn("more than one storage folder", done.stderr)

    def test_the_only_binds_that_can_be_the_same_path_on_both_sides_are_storage_and_the_socket(self):
        # The check takes the one bind with the same path on both sides, leaving out the socket: a new such bind
        # would make it name the wrong folder, or none.
        compose = (ROOT / "deploy" / "compose" / "docker.yml").read_text()
        same = []
        for source, target in re.findall(r"source: (.+)\n\s+target: (.+)", compose):
            default = re.fullmatch(r"\$\{[A-Z_]+:-([^}]+)\}", source)
            if source == target or (default and default.group(1) == target):
                same.append(target)
        self.assertEqual(sorted(same), ["${TQA_STORAGE_ROOT:?Set an absolute private storage directory}",
                                        "/var/run/docker.sock"])

    def test_the_section_s_words(self):
        text = self.removing()
        flat = " ".join(text.split())
        commands = "\n".join(shell_blocks(text))
        self.assertNotIn("compose.env", commands, "a half-deleted folder has none")
        self.assertIn("label=com.docker.compose.service=gateway", commands)
        for variable in re.findall(r"rm -rf \"?(\$\{?TQA_[A-Z_]*[^\s\"]*)", commands):
            self.assertTrue(variable.endswith(":?}"), variable)
        self.assertIn('source=${TQA_INSTALL_DIR:?}', commands)
        restore = re.search(r"tianon/toybox:[^\s]+", section(self.guide, "**To go back,**")).group(0)
        self.assertIn(restore + " rm -rf /install/storage", " ".join(commands.split()))
        for stays in ("images", "backups", "keys"):
            self.assertIn(stays, flat)
        # The dump alone can't bring the installation back: its saved keys are encrypted with install.key, which the
        # last block deletes, and it holds no workspace files.
        self.assertIn("also copy install.key, secrets.toml and models.toml", flat)
        self.assertIn("copy storage/", flat)
        self.assertNotIn("hold the installation's keys", flat)
        stop = " ".join(section(self.guide, "To stop the installation").split())
        for left in ("sandboxes", "test model"):
            self.assertIn(left, stop)


if __name__ == "__main__":
    unittest.main()
