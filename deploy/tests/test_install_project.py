"""INST-U-010: a new installation never takes another one's name. An installation is its Compose project (--name, or
tqa without it); a second one with a name that is already used replaced the first one's containers, met its database
with another password, and both stopped answering (a real try on 19 Dec 2026). Before any question, pull, file or
start, the installer refuses when containers of that name belong to another folder, running or stopped, or when that
name's database volume or networks are left without their containers, and says which folder and port the name
belongs to. A rerun of an unfinished installation refuses the same when the project's containers are another
folder's. Another installation's resources under other names are never in the way."""
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_install import Case, FakeIO, FakeSystem, install, private_file  # noqa: E402
import shell  # noqa: E402

NOTHING = "Nothing was written or started."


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
                           ports if state == "running" else ""),
                          (project + "-postgres-1", state, project, env, ""),
                          (project + "-web-1", state, project, env, ""))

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

    def test_a_running_first_installation_without_a_name_is_named_with_its_folder_and_port(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(ps=self.tqa_stack()))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("Without --name an installation is named tqa", out.text)
        self.assertIn("the installation in {}, at http://localhost:8080, running".format(self.first), out.text)
        self.assertIn("--name", out.text)

    def test_a_stopped_first_installation_with_the_same_name(self):
        self.first_env.write_text("COMPOSE_PROJECT_NAME=shop\nTQA_HTTP_PORT=8197\n")
        code, out, system = self.run_installer(self.yes("--name", "shop", "--port", "8198", "--network-pool",
                                                        "10.214.0.0/16"),
                                               system=self.system(ps=self.tqa_stack("exited", project="shop")))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("Another installation already has the name shop", out.text)
        self.assertIn("the installation in {}, at http://localhost:8197, stopped".format(self.first), out.text)

    def test_a_first_installation_whose_folder_is_gone(self):
        gone = self.home / "gone" / "compose.env"
        code, out, system = self.run_installer(self.yes(), system=self.system(
            ps=self.tqa_stack("exited", env=str(gone))))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn(str(gone.parent), out.text)
        self.assertIn("that folder is gone", out.text)

    def test_a_database_volume_left_without_its_containers(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(volumes="tqa_postgres\ttqa\n"))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("the Docker volume tqa_postgres", out.text)
        self.assertIn("docker volume rm tqa_postgres", out.text)
        self.assertIn("only if nobody needs", out.text)

    def test_networks_left_without_their_containers(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(
            networks="tqa_control\ttqa\ntqa-sandboxes\ttqa\n"))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("tqa_control", out.text)
        self.assertIn("tqa-sandboxes", out.text)

    def test_a_gateway_container_of_that_name_from_another_project(self):
        code, out, system = self.run_installer(self.yes(), system=self.system(
            ps=containers(("tqa-gateway", "exited", "old", "", ""))))
        self.assert_refused_before_anything(code, out, system)
        self.assertIn("tqa-gateway", out.text)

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
        self.assertIn("the installation in {}".format(self.first), out.text)
        self.assertFalse([c for c in system.commands if c[:2] == ["docker", "compose"] and "up" in c])
        self.assertTrue((self.install_dir / install.UNFINISHED).is_file(), "the mark was lost")

    def test_a_rerun_with_its_own_containers_finishes(self):
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        own = str(self.install_dir / "compose.env")
        code, out, _ = self.run_installer([], FakeIO(), self.system(
            ps=self.tqa_stack("exited", env=own), volumes="tqa_postgres\ttqa\n", networks="tqa_control\ttqa\n"))
        self.assertEqual(code, 0, out.text)


if __name__ == "__main__":
    unittest.main()
