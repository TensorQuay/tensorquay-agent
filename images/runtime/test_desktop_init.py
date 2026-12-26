"""SBX-U-031: desktop-init starts the runtime, and with it the browser, only once the window manager has announced itself
(found on 26 Dec 2026). A window that is there before openbox starts is taken over without the focus, so the keys of a whole
run went to no window. The script itself runs here, its fixed paths moved into a folder and its programs scripted."""
import os
import re
import socket
import subprocess
import tempfile
import time
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
ANNOUNCED = "_NET_SUPPORTING_WM_CHECK(WINDOW): window id # 0x200003"
NOT_YET = "_NET_SUPPORTING_WM_CHECK:  no such atom on any window."


class DesktopInit(unittest.TestCase):
    def setUp(self):
        # A socket's path has room for about 100 characters, so the folder sits right under /tmp.
        folder = tempfile.TemporaryDirectory(dir="/tmp", prefix="tqa-init-")
        self.addCleanup(folder.cleanup)
        self.folder = Path(folder.name)
        self.bin = self.folder / "bin"
        self.bin.mkdir()
        # Only that the sockets are there matters to the script; nobody answers on them.
        (self.folder / "run").mkdir()
        for name in ("X0", "run/bus"):
            server = socket.socket(socket.AF_UNIX)
            self.addCleanup(server.close)
            server.bind(str(self.folder / name))
        for name in ("Xvfb", "dbus-daemon", "x11vnc"):
            self.program(name, "exec sleep 30")
        for name in ("dbus-send", "python3"):
            self.program(name, "exit 0")
        self.program("xprop", "if [ -e {0}/managed ]; then echo '{1}'; else echo '{2}'; fi".format(
            self.folder, ANNOUNCED, NOT_YET))
        self.program("runtime", "if [ -e {0}/managed ]; then echo managed; else echo bare; fi > {0}/started".format(
            self.folder))

    def program(self, name, body):
        path = self.bin / name
        path.write_text("#!/bin/sh\n" + body + "\n")
        path.chmod(0o755)

    def start(self, seconds=None):
        """Runs the script to the runtime's end; what the runtime found at its start, and what the script said."""
        script = (HERE / "desktop-init.sh").read_text()
        for fixed, moved in (("/tmp/tqa-desktop", self.folder / "run"), ("/tmp/.X11-unix/X0", self.folder / "X0"),
                             ("/usr/local/bin/tqa-runtime", self.bin / "runtime")):
            self.assertIn(fixed, script)
            script = script.replace(fixed, str(moved))
        if seconds is not None:
            script, changed = re.subn(r"^MANAGER_SECONDS=\d+$", "MANAGER_SECONDS={}".format(seconds), script, flags=re.M)
            self.assertEqual(changed, 1, "the wait for the window manager has no bound")
        path = self.folder / "init.sh"
        path.write_text(script)
        env = {"PATH": "{}:/usr/bin:/bin".format(self.bin)}
        # Its own process group, so the parts it keeps up end with the case.
        with (self.folder / "said").open("w") as said:
            running = subprocess.Popen(["sh", str(path)], env=env, stdout=said, stderr=said, start_new_session=True)
            try:
                running.wait(timeout=20)
            finally:
                os.killpg(running.pid, 9)
                running.wait()
        return (self.folder / "started").read_text().strip(), (self.folder / "said").read_text()

    def test_the_runtime_starts_after_a_window_manager_that_is_slow(self):
        self.program("openbox", "sleep 1; : > {}/managed; exec sleep 30".format(self.folder))
        found, _ = self.start()
        self.assertEqual(found, "managed", "the browser's window could be there before the window manager")

    def test_one_that_never_comes_holds_the_task_up_no_longer_than_the_bound_and_is_said(self):
        self.program("openbox", "exec sleep 30")
        # The second display hangs: no look at it is ever answered.
        for display in (None, "exec sleep 30"):
            with self.subTest(display=display or "answers"):
                if display:
                    self.program("xprop", display)
                began = time.monotonic()
                found, said = self.start(seconds=1)
                self.assertEqual(found, "bare")
                self.assertLess(time.monotonic() - began, 10)
                self.assertIn("the window manager didn't announce itself", said)


if __name__ == "__main__":
    unittest.main()
