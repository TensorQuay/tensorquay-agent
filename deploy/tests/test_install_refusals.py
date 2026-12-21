"""What a person who installs for the first time meets when something is off (INST-U-016 to INST-U-020): the commands
the installer prints can be pasted whatever the folder's name; a folder it can't use is refused in words before any
question or download; model options that don't fit together are refused, never turned into the test model; Ctrl+C says
what is left; and a taken port is refused where another can be given, while a port only just released is free."""

import contextlib
import io
import os
from pathlib import Path
import shlex
import socket
import sys
import threading
import unittest
from unittest import mock

sys.path.insert(0, str(Path(__file__).resolve().parent))

from test_install import ADMIN_PASSWORD, ROOT, Case, FakeIO, FakeSystem, probe  # noqa: E402

import install  # noqa: E402


def printed_commands(text):
    """The Compose commands a text holds, each cut where its sentence goes on."""
    found = []
    for line in text.splitlines():
        for part in line.split("docker compose ")[1:]:
            found.append("docker compose " + part.split(", then ")[0].split(", the test model")[0].rstrip("."))
    return found


class PrintedCommands(Case):
    """INST-U-016."""

    def setUp(self):
        super().setUp()
        self.install_dir = self.home / "my data" / "tensor quay's"

    def assert_pasted(self, text):
        commands = printed_commands(text)
        self.assertTrue(commands, text)
        for command in commands:
            words = shlex.split(command)
            self.assertEqual(words[words.index("--env-file") + 1], str(self.install_dir / "compose.env"), command)
            self.assertEqual(words[words.index("-f") + 1], "deploy/compose/docker.yml", command)

    def test_the_stop_line_of_an_existing_installation(self):
        self.install_dir.mkdir(parents=True)
        (self.install_dir / "compose.env").write_text("TQA_HTTP_PORT=8081\n")
        code, out, _ = self.run_installer(self.yes())
        self.assertEqual(code, 2)
        self.assert_pasted(out.text)

    def test_the_preview_of_a_new_installation_and_of_a_rerun(self):
        code, out, _ = self.run_installer(self.yes("--dry-run"))
        self.assertEqual(code, 0, out.text)
        self.assert_pasted(out.text)
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(up_fails=lambda env: "boom"))
        self.assertEqual(code, 3, out.text)
        code, out, _ = self.run_installer(self.yes("--dry-run"))
        self.assertEqual(code, 0, out.text)
        self.assert_pasted(out.text)

    def test_the_preview_names_the_pull_script_so_that_it_can_be_pasted(self):
        # The checkout's own folder can hold a space too.
        checkout = self.home / "a checkout"
        checkout.symlink_to(ROOT)
        out = FakeIO()
        code = install.main(["--install-dir", str(self.install_dir)] + self.yes("--dry-run"), io=out,
                            system=FakeSystem(), repository=checkout)
        self.assertEqual(code, 0, out.text)
        line = next(line for line in out.lines if line.startswith("Would run: "))
        self.assertEqual(shlex.split(line.removeprefix("Would run: ").split(", docker compose ")[0])[0],
                         str(checkout / "deploy" / "pull-images.sh"))

    def test_the_log_line_when_the_gateway_never_gets_ready(self):
        code, out, _ = self.run_installer(self.yes(), system=FakeSystem(ready_after=10_000))
        self.assertEqual(code, 3, out.text)
        self.assert_pasted(out.text)


class FolderRefused(Case):
    """INST-U-017: exit 2 in words, before any command, question or file."""

    def refused(self, folder, *more):
        io_, system = FakeIO(), FakeSystem()
        code = install.main(["--install-dir", str(folder), *more], io=io_, system=system, repository=ROOT)
        self.assertEqual((code, system.commands, io_.prompts), (2, [], []), io_.text)
        return io_.text

    def test_a_settings_file_without_settings_isn_t_called_an_installation(self):
        self.install_dir.mkdir(parents=True)
        for text in ("", "\n# nothing yet\n"):
            with self.subTest(text):
                (self.install_dir / "compose.env").write_text(text)
                said = self.refused(self.install_dir)
                self.assertIn(str(self.install_dir / "compose.env"), said)
                self.assertIn("none of an installation's settings", said)
                self.assertIn("--install-dir", said)
                for wrong in ("http://localhost", "already an installation", "Upgrading", "docker compose"):
                    self.assertNotIn(wrong, said)
                self.assertEqual((self.install_dir / "compose.env").read_text(), text)

    def test_a_file_where_the_folder_should_go(self):
        file = self.home / "regular file"
        file.write_text("mine")
        self.assertIn("{} is a file, not a folder".format(file), self.refused(file))
        self.assertIn("{} is a file, not a folder".format(file), self.refused(file / "data" / "tensorquay"))
        self.assertEqual(file.read_text(), "mine")

    def test_a_link_that_leads_to_no_folder(self):
        link = self.home / "link"
        for target in (self.home / "gone", link):
            with self.subTest(target.name):
                link.symlink_to(target)
                for folder in (link, link / "tensorquay"):
                    self.assertIn("{} is a link that leads to no folder".format(link), self.refused(folder))
                link.unlink()

    @unittest.skipIf(os.geteuid() == 0, "root can write everywhere")
    def test_a_folder_this_account_can_t_write_or_look_into(self):
        parent = self.home / "another's"
        parent.mkdir()
        self.addCleanup(parent.chmod, 0o700)
        for mode in (0o500, 0o000):
            with self.subTest(oct(mode)):
                parent.chmod(mode)
                said = self.refused(parent / "tensorquay")
                self.assertIn(str(parent), said)
                self.assertIn("This account can't", said)
                self.assertIn("--install-dir", said)

    def test_a_folder_below_ones_that_don_t_exist_yet_is_made(self):
        self.install_dir = self.home / "new" / "deeper" / "tensorquay"
        code, out, _ = self.run_installer(self.yes())
        self.assertEqual(code, 0, out.text)


class ModelOptions(Case):
    """INST-U-018."""

    def stops(self, argv):
        said = io.StringIO()
        with contextlib.redirect_stderr(said), self.assertRaises(SystemExit) as stopped:
            self.run_installer(argv)
        self.assertEqual(stopped.exception.code, 2)
        self.assert_nothing_written()
        return said.getvalue()

    def test_the_test_model_takes_no_model_server_s_options(self):
        for more in (["--model-url", "https://models.example/v1"], ["--model", "example-model"],
                     ["--key-file", "/nowhere"], ["--context", "8192"]):
            with self.subTest(more[0]):
                self.assertIn("--fake-model can't go with " + more[0], self.stops(self.yes(*more)))

    def test_yes_never_turns_a_model_without_its_server_into_the_test_model(self):
        for more in (["--model", "example-model"], ["--key-file", "/nowhere"], ["--context", "8192"]):
            for preview in ([], ["--dry-run"]):
                with self.subTest(more[0], preview=bool(preview)):
                    argv = [arg for arg in self.yes(*more, *preview) if arg != "--fake-model"]
                    self.assertIn(more[0] + " needs --model-url", self.stops(argv))

    def test_enter_for_the_test_model_is_refused_when_a_model_was_named(self):
        out = FakeIO(["", "", "https://models.example/v1", ""])
        code, out, _ = self.run_installer(["--model", "example-model", "--admin-email", "ana@example.org",
                                           "--admin-password-file", str(self.password_file)], out,
                                          FakeSystem(probe=probe()))
        self.assertEqual(code, 0, out.text)
        self.assertIn("--model is for a model server", out.text)
        self.assertEqual(len([prompt for prompt in out.prompts if prompt.startswith("Which model server?")]), 2)
        self.assertIn('"example-model"', (self.install_dir / "models.toml").read_text())

    def test_yes_alone_still_takes_the_test_model(self):
        code, out, _ = self.run_installer([arg for arg in self.yes() if arg != "--fake-model"])
        self.assertEqual(code, 0, out.text)


class Interrupted(Case):
    """INST-U-019: Ctrl+C ends with exit 130 and one short message, never a traceback."""

    def interrupt(self, argv, io_=None, system=None):
        try:
            code, out, system = self.run_installer(argv, io_, system)
        except KeyboardInterrupt:
            self.fail("Ctrl+C ended in a traceback")  # unittest itself would stop at it
        self.assertEqual(code, 130, out.text)
        self.assertEqual(out.text.count("Stopped."), 1, out.text)
        self.assertNotIn(ADMIN_PASSWORD, out.text)
        return out.text.split("Stopped.", 1)[1], system

    def at(self, *words):
        """A host on which the person presses Ctrl+C while the command that holds these words runs."""
        system = FakeSystem()
        answer = system.run

        def run(args, **options):
            if all(any(word in str(arg) for arg in args) for word in words):
                system.commands.append(list(args))
                raise KeyboardInterrupt
            return answer(args, **options)
        system.run = run
        return system

    def test_at_a_question_and_at_the_password(self):
        for prompt in ("ask", "secret"):
            with self.subTest(prompt):
                out = FakeIO([""])
                setattr(out, prompt, mock.Mock(side_effect=KeyboardInterrupt))
                said, _ = self.interrupt(["--fake-model", "--admin-email", "ana@example.org"], out)
                self.assertIn("Nothing was installed", said)
                self.assert_nothing_written()

    def test_while_the_images_are_pulled(self):
        said, _ = self.interrupt(self.yes(), system=self.at("pull-images.sh"))
        self.assertIn("Nothing was installed", said)
        self.assertIn("images already pulled", said)
        self.assert_nothing_written()

    def test_while_the_files_are_written_nothing_half_made_stays(self):
        real, mark = install.install_files.create, install.install_mark.write

        def half(env, repository):
            Path(env["TQA_INSTALL_DIR"]).mkdir(parents=True)
            raise KeyboardInterrupt

        def cut(path, *more):
            mark(path, *more)
            raise KeyboardInterrupt
        for name, target, effect in (("in the files", (install.install_files, "create"), half),
                                     ("in the mark", (install.install_mark, "write"), cut)):
            with self.subTest(name), mock.patch.object(*target, side_effect=effect):
                said, _ = self.interrupt(self.yes())
                self.assertIn("Nothing was installed", said)
                self.assert_nothing_written()
        self.assertIs(install.install_files.create, real)

    def test_while_it_starts_the_files_stay_and_the_rerun_finishes(self):
        pool = ["--name", "second", "--network-pool", "10.214.0.0/16"]
        said, _ = self.interrupt(self.yes(*pool), system=self.at("compose", "up"))
        self.assertIn("The files stay in " + str(self.install_dir), said)
        self.assertIn("run deploy/install.sh again with --install-dir " + shlex.quote(str(self.install_dir)), said)
        self.assertNotIn("cause is fixed", said)
        self.assertIn('cidr = "10.214.0.0/16"', (self.install_dir / "gateway.toml").read_text())
        code, out, _ = self.run_installer(["--yes"])
        self.assertEqual(code, 0, out.text)

    def test_while_microvms_are_added_the_installation_stays(self):
        added = mock.Mock(side_effect=KeyboardInterrupt)
        with mock.patch.object(install.Installer, "microvms", return_value=mock.Mock(run=added)):
            said, _ = self.interrupt(self.yes("--microvms"))
        added.assert_called_once()
        # The gateway may have been restarting just then: not "is ready", but what brings it back.
        self.assertNotIn("is ready", said)
        self.assertIn("The installation at http://localhost:8080 stays", said)
        self.assertIn("brings the gateway back", said)
        self.assertIn("deploy/microvms.sh --install-dir " + shlex.quote(str(self.install_dir)), said)
        self.assertNotIn("Nothing was installed", said)


class Ports(Case):
    """INST-U-020."""

    def test_a_taken_port_option_stops_before_the_first_question(self):
        code, out, _ = self.run_installer(["--port", "8151"], system=FakeSystem(busy_ports={8151}))
        self.assertEqual((code, out.prompts), (2, []), out.text)
        self.assertIn("Port 8151 is already in use on this computer", out.text)
        self.assertIn("--port", out.text)
        self.assertNotIn("8080", out.text)
        self.assert_nothing_written()

    def test_the_port_option_fixes_the_port_of_the_address(self):
        with self.assertRaises(install.Refused) as refused:
            install.check_address("http://localhost:38779", port_free=lambda port: True, port=8151)
        self.assertIn("http://localhost:8151", str(refused.exception))
        self.assertIn("without --port", str(refused.exception))
        self.assertNotIn("8080", str(refused.exception))

    def test_a_taken_port_says_what_works_for_each_kind_of_address(self):
        for text, works in (("http://localhost:8080", "http://localhost:8081"),
                            ("https://agent.example.org", "run again with --port")):
            with self.subTest(text), self.assertRaises(install.Refused) as refused:
                install.check_address(text, port_free=lambda port: port != 8080)
            self.assertIn("Port 8080 is already in use", str(refused.exception))
            self.assertIn(works, str(refused.exception))

    def test_a_port_is_taken_while_something_listens_and_free_right_after(self):
        system = install.HostSystem(ROOT)
        for host in ("127.0.0.1", "0.0.0.0"):
            with self.subTest(host):
                listener = socket.socket()
                listener.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
                listener.bind((host, 0))
                listener.listen()
                port = listener.getsockname()[1]
                self.assertFalse(system.port_free(port), "something listens there")
                # The server's side closes first, so the port keeps a connection in TIME-WAIT, as a removed
                # installation's does for a minute.
                client = socket.create_connection(("127.0.0.1", port))
                served = threading.Thread(target=lambda: [accepted.close() for accepted in self.accept(listener, 2)])
                served.start()
                with contextlib.suppress(OSError):
                    client.recv(1)
                client.close()
                socket.create_connection(("127.0.0.1", port)).close()
                served.join(10)
                listener.close()
                with socket.socket() as plain, self.assertRaises(OSError, msg="no connection waits: nothing proved"):
                    plain.bind(("127.0.0.1", port))
                self.assertTrue(system.port_free(port), "nothing listens there any more")

    def test_a_port_held_for_one_program_alone_is_taken(self):
        """Bound, not listening yet, and not shared (no SO_REUSEADDR); one that shares it can't be told from a closed
        connection's."""
        with socket.socket() as holder:
            holder.bind(("127.0.0.1", 0))
            self.assertFalse(install.HostSystem(ROOT).port_free(holder.getsockname()[1]))

    @staticmethod
    def accept(listener, count):
        listener.settimeout(10)
        for _ in range(count):
            yield listener.accept()[0]


class Guide(unittest.TestCase):
    """INST-U-021: the install guide agrees with the release and with what step 0 prints."""

    def setUp(self):
        self.guide = (ROOT / "deploy" / "README.md").read_text()

    def test_the_runtime_s_revision_is_this_version_s(self):
        limits = (ROOT / "crates" / "tqa-types" / "src" / "limits.rs").read_text()
        revision = limits.split("pub const PROTOCOL_REVISION: u16 = ", 1)[1].split(";", 1)[0]
        self.assertIn("this version's runtime is revision {})".format(revision), " ".join(self.guide.split()))

    def test_a_model_endpoint_isn_t_required_to_try_it(self):
        opening = " ".join(self.guide.split("\n## ", 1)[0].split())
        self.assertNotIn("a model endpoint are also required", opening)
        self.assertIn("scripted test model", opening)

    def test_step_1_s_block_never_replaces_the_images_step_0_printed(self):
        step = self.guide.split("\n### 1. Choose the settings", 1)[1].split("\n### 2.", 1)[0]
        block = step.split("```sh\n", 1)[1].split("```", 1)[0]
        self.assertIn("export TQA_HTTP_PORT=", block)
        for name in ("TQA_RUNTIME_IMAGE", "TQA_GATEWAY_IMAGE", "TQA_WEB_IMAGE"):
            self.assertNotIn("export {}=".format(name), block)
            self.assertIn(name, step.split("```sh\n", 1)[0] + block)


if __name__ == "__main__":
    unittest.main()
