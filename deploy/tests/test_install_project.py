"""INST-U-010: a new installation never takes another one's name. An installation is its Compose project (--name, or
tqa without it); a second one with a name that is already used replaced the first one's containers, met its database
with another password, and both stopped answering (a real try on 19 Dec 2026). Before any question, pull, file or
start, the installer refuses when containers of that name belong to another folder, running or stopped, or when that
name's database volume or networks are left without their containers, and says which folder and port the name
belongs to. A rerun of an unfinished installation refuses the same when the project's containers are another
folder's. Another installation's resources under other names are never in the way."""
from pathlib import Path
import os
import shlex
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_install import Case, FakeIO, FakeSystem, install, private_file  # noqa: E402
import shell  # noqa: E402

NOTHING = "Nothing was written or started."


def printed_commands(text):
    """The command lines as printed: each on a line of its own, indented, nothing after it."""
    return [line.strip() for line in text.splitlines() if line.startswith("    ")]


def containers(*rows):
    # name, state, Compose project, its environment file, published ports: as the installer's `docker ps -a` lists them.
    return "".join("\t".join(row) + "\n" for row in rows)


class AnotherInstallation(Case):
    def setUp(self):
        super().setUp()
        self.first = self.home / "first"
        self.first.mkdir()
        self.first_env = private_file(self.first, "compose.env", "COMPOSE_PROJECT_NAME=tqa\nTQA_HTTP_PORT=8080\n")

    def tqa_stack(self, state="running", ports="127.0.0.1:8080->8080/tcp", project="tqa", env=None):
        env = str(self.first_env) if env is None else env
        return containers(("tqa-gateway" if project == "tqa" else "tqa-gateway-" + project, state, project, env,
                           ports if state == "running" else "", "", project + "_control", "gateway"),
                          (project + "-postgres-1", state, project, env, "", "", project + "_control", "postgres"),
                          (project + "-web-1", state, project, env, "", "", project + "_web", "web"))

    def system(self, ps="", volumes="", networks="", **options):
        system = FakeSystem(**options)
        system.listings = {"ps": ps, "volume": volumes, "network": networks}
        return system

    def assert_refused_before_anything(self, code, out, system):
        self.assertEqual(code, 2, out.text)
        self.assertIn(NOTHING, out.text)
        self.assert_nothing_written()
        names = [" ".join(command) for command in system.commands]
        self.assertFalse([name for name in names if "pull-images.sh" in name or "docker compose" in name], names)
        self.assertEqual(out.prompts, [], "asked before refusing")

    def assert_way_back_before_removal(self, out):
        # An installation shut down with the guide's own `docker compose ... down` looks exactly like this: its folder
        # and its data are still there, so its way back comes first, the removal only after.
        self.assertIn("shut down", out.text)
        back = "docker compose --env-file FOLDER/compose.env -f deploy/compose/docker.yml up -d --no-build --wait"
        self.assertIn(back, printed_commands(out.text))
        self.assertIn("in place of FOLDER", out.text)
        self.assertIn("from the checkout of the release it was installed with", out.text)
        self.assertLess(out.text.index(back), out.text.index("down --volumes"))

    def assert_no_removal(self, out):
        for removal in ("down --volumes", "docker rm", "docker volume rm", "docker network rm", "rm -rf"):
            self.assertNotIn(removal, out.text)

    def test_a_running_first_installation_without_a_name_is_named_with_its_folder_and_port(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=self.tqa_stack()))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("Without --name an installation is named tqa", out.text)
        self.assertIn("the installation in {}, at http://localhost:8080, running".format(self.first), out.text)
        self.assertIn("--name", out.text)
        self.assert_no_removal(out)

    def test_a_stopped_first_installation_with_the_same_name(self):
        self.first_env.write_text("COMPOSE_PROJECT_NAME=shop\nTQA_HTTP_PORT=8197\n")
        code, out, system = self.run_installer(self.yes("--name", "shop", "--port", "8198", "--network-pool",
                                                        "10.214.0.0/16"),
                                               system=self.system(ps=self.tqa_stack("exited", project="shop")))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("Another installation already has the name shop", out.text)
        self.assertIn("the installation in {}, at http://localhost:8197, stopped".format(self.first), out.text)
        self.assert_no_removal(out)

    def test_a_first_installation_whose_folder_is_gone(self):
        gone = self.home / "gone" / "compose.env"
        code, out, system = self.run_installer(self.yes(), system=self.system(
            ps=self.tqa_stack("exited", env=str(gone))))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn(str(gone.parent), out.text)
        self.assertIn("that folder is gone", out.text)
        self.assertIn("If nobody needs that installation", out.text)
        self.assertIn("docker compose -p tqa down --volumes", out.text)
        self.assertIn("the Docker volume tqa_postgres goes too, whichever installation made it", out.text)

    def test_a_database_volume_left_without_its_containers(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(volumes="tqa_postgres\ttqa\n"))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("the Docker volume tqa_postgres", out.text)
        self.assertIn("docker compose -p tqa down --volumes", out.text)
        self.assertIn("If nobody needs that installation", out.text)
        self.assert_way_back_before_removal(out)

    def test_networks_left_without_their_containers(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(
            networks="tqa_control\ttqa\ntqa-sandboxes\ttqa\n"))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("tqa_control", out.text)
        self.assertIn("tqa-sandboxes", out.text)
        self.assertIn("docker compose -p tqa down --volumes", out.text)
        self.assert_way_back_before_removal(out)

    def test_a_gateway_container_of_that_name_from_another_project(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(
            ps=containers(("tqa-gateway", "exited", "old", "", ""))))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("tqa-gateway", out.text)
        # The container in the way is another project's: name it and that project, and offer no removal of tqa.
        self.assertIn("project old", out.text)
        self.assertNotIn("-p tqa", out.text)
        self.assert_no_removal(out)

    def test_half_taken_over_with_the_second_folder_deleted_offers_no_removal(self):
        # The first try of 19 Dec 2026, then the second folder deleted: gateway and database name the gone folder,
        # the web app the first one, which is there. down --volumes would delete the first one's database.
        gone = str(self.home / "second" / "compose.env")
        mixed = containers(("tqa-gateway", "exited", "tqa", gone, ""), ("tqa-postgres-1", "running", "tqa", gone, ""),
                           ("tqa-web-1", "running", "tqa", str(self.first_env), ""))
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=mixed))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("the installation in {}".format(self.first), out.text)
        self.assert_no_removal(out)

    def test_containers_without_a_folder_label_offer_no_removal(self):
        # Started by hand with exported settings: unknown is not gone.
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=self.tqa_stack(env="")))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("tqa-gateway", out.text)
        self.assertIn("running", out.text)
        self.assert_no_removal(out)

    def test_other_names_are_never_in_the_way(self):
        code, out, _ = self.run_installer(self.yes(), system=self.system(
            ps=self.tqa_stack(project="shop"), volumes="shop_postgres\tshop\n",
            networks="shop_control\tshop\ntqa-sandboxes-shop\tshop\n"))
        self.assertEqual(code, 0, out.text)

    def test_a_listing_that_fails_changes_nothing(self):
        failed = shell.CommandFailed(["docker", "ps"], 1, "Cannot connect to the Docker daemon")
        code, out, _ = self.run_installer(self.yes(), system=self.system(ps=failed))
        self.assertEqual(code, 0, out.text)

    def test_a_rerun_refuses_when_the_project_s_containers_are_another_folder_s(self):
        failed = FakeSystem(up_fails=lambda env: "boom")
        code, out, _ = self.run_installer(self.yes(), system=failed)
        self.assertEqual(code, 3, out.text)
        code, out, system = self.run_installer([], FakeIO(), self.system(ps=self.tqa_stack("exited")))
        self.assertEqual(code, 2, out.text)
        self.assertIn("the installation's in {}".format(self.first), out.text)
        self.assertFalse([c for c in system.commands if c[:2] == ["docker", "compose"] and "up" in c])
        self.assertTrue((self.install_dir / install.UNFINISHED).is_file(), "the mark was lost")

    def test_a_rerun_with_its_own_containers_finishes(self):
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        own = str(self.install_dir / "compose.env")
        code, out, _ = self.run_installer([], FakeIO(), self.system(
            ps=self.tqa_stack("exited", env=own), volumes="tqa_postgres\ttqa\n", networks="tqa_control\ttqa\n"))
        self.assertEqual(code, 0, out.text)

    @unittest.skipIf(os.geteuid() == 0, "root looks into every folder")
    def test_a_folder_this_account_may_not_look_into(self):
        # A second administrator in the docker group, the first one's home closed: no traceback, no "gone", and no
        # port read from a file that can't be read (the published one is said).
        closed = self.home / "closed"
        (closed / "first").mkdir(parents=True)
        env = closed / "first" / "compose.env"
        env.write_text("TQA_HTTP_PORT=9999\n")
        closed.chmod(0)
        self.addCleanup(closed.chmod, 0o700)
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=self.tqa_stack(env=str(env))))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("the installation in {}, at http://localhost:8080, running".format(env.parent), out.text)
        self.assertNotIn("gone", out.text)
        self.assertNotIn("9999", out.text)
        self.assert_no_removal(out)

    def test_a_gone_installation_s_test_model_and_sandboxes_are_named_before_compose(self):
        gone = self.home / "gone" / "compose.env"
        ps = self.tqa_stack("exited", env=str(gone)) + containers(
            ("tqa-fake-model", "running", "", "", "", "", "tqa_control"),
            ("tqa-sbx-1a2b", "exited", "", "", "", "tqa-sandboxes", "tqa-sbx-0f0f"))
        networks = ("tqa_control\ttqa\t\tcontrol\ntqa-sandboxes\ttqa\ttqa-sandboxes\tsandboxes\n"
                    "tqa-sbx-0f0f\t\ttqa-sandboxes\t\n")
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=ps, networks=networks))
        self.assert_refused_before_anything(code, out, system)
        text = out.text
        # The gateway first: while it runs it can start a removed watcher's sandbox again.
        self.assertEqual(printed_commands(text), ["docker rm -f tqa-gateway", "docker rm -f tqa-fake-model tqa-sbx-1a2b",
                                                  "docker compose -p tqa down --volumes",
                                                  "docker network rm tqa-sbx-0f0f"])
        self.assertLess(text.index("docker rm -f tqa-fake-model"), text.index("docker compose -p tqa down --volumes"))
        self.assertLess(text.index("docker compose -p tqa down --volumes"), text.index("docker network rm"))

    def test_a_rerun_refuses_when_any_container_is_another_folder_s(self):
        # The real try of 19 Dec 2026: the web container stayed the first installation's.
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        own = str(self.install_dir / "compose.env")
        mixed = containers(("tqa-gateway", "exited", "tqa", own, ""), ("tqa-postgres-1", "running", "tqa", own, ""),
                           ("tqa-web-1", "running", "tqa", str(self.first_env), ""))
        code, out, system = self.run_installer([], FakeIO(), self.system(ps=mixed))
        self.assertEqual(code, 2, out.text)
        self.assertIn(str(self.first), out.text)
        # This one has containers too: first how the first one comes back whole, then that this folder can go.
        self.assertNotIn("is only its folder", out.text)
        up = "docker compose --env-file {} -f deploy/compose/docker.yml up -d --no-build --wait".format(self.first_env)
        self.assertEqual(printed_commands(out.text), [up])
        self.assertIn("from the checkout of the release it was installed with", out.text)
        self.assertLess(out.text.index(up), out.text.index("remove that folder"))
        self.assert_no_removal(out)

    def test_a_rerun_through_a_link_to_its_own_folder_finishes(self):
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        link = self.home / "link"
        link.symlink_to(self.install_dir)
        code, out, _ = self.run_installer([], FakeIO(), self.system(
            ps=self.tqa_stack("exited", env=str(link / "compose.env"))))
        self.assertEqual(code, 0, out.text)

    def test_a_refused_rerun_says_whose_the_name_is_and_what_could_be_removed(self):
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        code, out, _ = self.run_installer([], FakeIO(), self.system(ps=self.tqa_stack()))
        self.assertEqual(code, 2, out.text)
        self.assertNotIn("Give this one a name of its own with --name", out.text)
        self.assertIn("The name tqa is now the installation's in {}".format(self.first), out.text)
        self.assertIn("This unfinished installation is only its folder, {}".format(self.install_dir), out.text)
        self.assertIn("another --name, --port and --network-pool", out.text)
        self.assertTrue(self.install_dir.is_dir(), "the unfinished folder was removed")
        self.assert_no_removal(out)

    def test_the_way_back_quotes_a_folder_with_a_space(self):
        spaced = self.home / "my first"
        spaced.mkdir()
        env = private_file(spaced, "compose.env", "COMPOSE_PROJECT_NAME=tqa\nTQA_HTTP_PORT=8080\n")
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        own = str(self.install_dir / "compose.env")
        mixed = containers(("tqa-gateway", "exited", "tqa", own, ""), ("tqa-web-1", "running", "tqa", str(env), ""))
        code, out, _ = self.run_installer([], FakeIO(), self.system(ps=mixed))
        self.assertEqual(code, 2, out.text)
        self.assertIn("--env-file '{}' -f".format(env), out.text)

    def test_every_printed_command_is_a_whole_command_on_its_own_line(self):
        # A copied "down --volumes." or "docker network rm x." fails: no command shares its line with the words.
        gone = self.home / "gone" / "compose.env"
        cases = {
            "gone": self.system(ps=self.tqa_stack("exited", env=str(gone)) + containers(
                ("tqa-fake-model", "running", "", "", "", "", "tqa_control"),
                ("tqa-sbx-1a2b", "exited", "", "", "", "tqa-sandboxes", "tqa-sbx-0f0f")),
                networks="tqa-sandboxes\ttqa\ttqa-sandboxes\tsandboxes\ntqa-sbx-0f0f\t\ttqa-sandboxes\t\n"),
            "volume": self.system(volumes="tqa_postgres\ttqa\n"),
        }
        for label, system in cases.items():
            with self.subTest(label):
                code, out, _ = self.run_installer(self.yes(), system=system)
                self.assertEqual(code, 2, out.text)
                lines = printed_commands(out.text)
                self.assertTrue(lines, out.text)
                for line in lines:
                    words = shlex.split(line)
                    self.assertEqual(words[0], "docker", line)
                    self.assertFalse(set(";.:,") & {line[-1]}, line)
                    self.assertNotIn(";", line)
                    self.assertNotIn("<", line)
                for line in out.text.splitlines():
                    if "docker " in line and not line.startswith("    "):
                        self.fail("a command inside the words: " + line)


    def test_a_folder_without_its_compose_env_points_to_the_guide_and_offers_no_command(self):
        # INST-U-014: half deleted by hand (storage/ can't go without the guide's helper); the folder is still there.
        half = self.home / "half"
        (half / "storage").mkdir(parents=True)
        ps = self.tqa_stack("running", env=str(half / "compose.env"))
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=ps))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("its compose.env is gone", out.text)
        self.assertIn('"Removing an installation" in deploy/README.md', out.text)
        self.assertEqual(printed_commands(out.text), [])
        self.assert_no_removal(out)

    def test_a_removal_names_only_its_own_project_s_model_sandboxes_and_networks(self):
        # Names that don't follow the pattern: this project's were made by hand, and another installation's test
        # model and sandboxes carry the names a pattern makes for tqa. Their networks tell whose they are.
        gone = str(self.home / "gone" / "compose.env")
        ps = self.tqa_stack("exited", env=gone) + containers(
            ("tqa-fake-model-x1", "running", "", "", "", "", "tqa_control"),
            ("tqa-sbx-aa", "exited", "", "", "", "own-sbx", "tqa-sbx-n1"),
            ("tqa-gateway-review", "running", "review", str(self.first_env), "", "", "review_control,review-sbx"),
            ("tqa-fake-model", "running", "", "", "", "", "review_control"),
            ("tqa-sbx-bb", "running", "", "", "", "tqa-sandboxes", "tqa-sbx-n2"))
        # name, Compose project, TensorQuay instance, the project's own key for it
        networks = ("tqa_control\ttqa\t\tcontrol\nown-sbx\ttqa\town-sbx\tsandboxes\ntqa-sbx-n1\t\town-sbx\t\n"
                    "review_control\treview\t\tcontrol\ntqa-sandboxes\treview\ttqa-sandboxes\tsandboxes\n"
                    "tqa-sbx-n2\t\ttqa-sandboxes\t\n")
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=ps, networks=networks))
        self.assert_refused_before_anything(code, out, system)
        self.assertEqual(printed_commands(out.text), ["docker rm -f tqa-gateway",
                                                      "docker rm -f tqa-fake-model-x1 tqa-sbx-aa",
                                                      "docker compose -p tqa down --volumes",
                                                      "docker network rm tqa-sbx-n1"])


if __name__ == "__main__":
    unittest.main()
