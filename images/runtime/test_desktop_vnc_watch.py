"""SBX-U-030: a VNC server that hangs is ended, so desktop-init starts it again (18.6.3; seen on 23 Dec 2026: x11vnc, asked
to stop again and again, stayed alive and silent, and a person's screen froze for good). Fixture servers on loopback stand
in for it; `kill` only notes that it was called."""
import importlib.util
import re
import socket
import struct
import threading
import unittest
from pathlib import Path

HERE = Path(__file__).resolve().parent
SCRIPT = HERE / "desktop-vnc-watch.py"


def watcher():
    spec = importlib.util.spec_from_file_location("vnc_watch", SCRIPT)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


class Server:
    """Accepts connections and answers each with the first `steps` of a VNC server's handshake, then keeps still. A list
    gives each connection its own."""

    def __init__(self, steps):
        self.steps, self.open, self.seen = steps, [], 0
        self.listener = socket.create_server(("127.0.0.1", 0))
        self.port = self.listener.getsockname()[1]
        threading.Thread(target=self.serve, daemon=True).start()

    def serve(self):
        while True:
            try:
                connection, _ = self.listener.accept()
            except OSError:
                return
            self.seen += 1
            self.open.append(connection)
            steps = self.steps[self.seen - 1] if isinstance(self.steps, list) else self.steps
            threading.Thread(target=self.answer, args=(connection, steps), daemon=True).start()

    def answer(self, connection, answered):
        name = b"desktop"
        steps = [(b"RFB 003.008\n", 12), (b"\x01\x01", 1), (b"\0\0\0\0", 1),
                 (struct.pack(">HH16sI", 1280, 800, b"\0" * 16, len(name)) + name, 0)]
        try:
            for words, expected in steps[:answered]:
                connection.sendall(words)
                while expected:
                    got = connection.recv(expected)
                    if not got:
                        return
                    expected -= len(got)
        except OSError:
            pass

    def close(self):
        self.listener.close()
        for connection in self.open:
            connection.close()


class DesktopVncWatch(unittest.TestCase):
    def rounds(self, port, count):
        """How often the server was ended in `count` looks, none of them waited for."""
        ended, looks = [], iter(range(count))

        class Over(Exception):
            pass

        def wait(_seconds):
            if next(looks, None) is None:
                raise Over
        with self.assertRaises(Over):
            watcher().watch(port, wait=wait, kill=lambda: ended.append(1), patience=0.3)
        return len(ended)

    def server(self, steps):
        server = Server(steps)
        self.addCleanup(server.close)
        return server

    def test_a_server_that_answers_is_left_alone(self):
        server = self.server(4)
        self.assertEqual(self.rounds(server.port, 5), 0)
        self.assertEqual(server.seen, 5)

    def test_a_silent_one_is_ended_at_the_second_look_and_not_before(self):
        self.assertEqual(self.rounds(self.server(0).port, 1), 0)
        self.assertEqual(self.rounds(self.server(0).port, 2), 1)

    def test_so_is_one_that_greets_and_then_hangs(self):
        for steps in (1, 2, 3):
            with self.subTest(steps=steps):
                self.assertEqual(self.rounds(self.server(steps).port, 2), 1)

    def test_silent_looks_with_an_answer_between_them_are_not_two_in_a_row(self):
        server = self.server([0, 4, 0, 4, 0])
        self.assertEqual(self.rounds(server.port, 5), 0)
        self.assertEqual(server.seen, 5)

    def test_one_that_isnt_there_is_being_started_again_already(self):
        gone = self.server(4)
        gone.close()
        self.assertEqual(self.rounds(gone.port, 5), 0)

    def test_the_desktops_init_runs_it_and_the_image_has_it(self):
        init = (HERE / "desktop-init.sh").read_text()
        self.assertIn("python3 -I /usr/local/lib/tqa/desktop-vnc-watch.py", init)
        self.assertLess(init.index(': > "$READY"'), init.index("python3 -I /usr/local/lib/tqa/desktop-vnc-watch.py"), "never beside the warm-up's viewer")
        stage = (HERE / "Dockerfile").read_text().split("FROM desktop-spike-os AS desktop-os", 1)[1].split("\nFROM ", 1)[0]
        self.assertRegex(stage, re.compile(r"^COPY --chmod=0644 images/runtime/desktop-vnc-watch\.py /usr/local/lib/tqa/desktop-vnc-watch\.py$", re.M))
        self.assertIn("!images/runtime/desktop-vnc-watch.py", (HERE / "Dockerfile.dockerignore").read_text().splitlines())


if __name__ == "__main__":
    unittest.main()
