"""SOAK-005's evidence (18.5.1 harness): the soak keeps each microVM task's runtime log, followed live from its VM host,
so a guest that ends and is torn down at once still leaves its last lines (soak h, 15 Dec 2026: the VM host was removed
4 s after the guest powered off, and only Docker tasks' runtime logs were kept). Bounded for a 24 h soak's hundreds of
VM hosts: a VM host's tail goes to disk once its follow ends, each VM host keeps 2 MiB, and all VM logs 512 MiB."""
import io
import shutil
import tempfile
import threading
import unittest
from pathlib import Path
from unittest import mock

import soak_stack
from soak_audit import AuditError
import soak_vm_logs

SECRET = "fixture postgres word"
ENV = {"TQA_POSTGRES_PASSWORD": SECRET, "DOCKER_HOST": "unix:///fixture/docker.sock"}


def record(identity, backend="firecracker"):
    labels = {"tqa.conversation": "conv-a"}
    if backend:
        labels["tqa.backend"] = backend
    return {"Id": identity, "Config": {"Labels": labels}, "State": {"Running": True}}


class Chunked(io.BytesIO):
    """A pipe that hands over at most `chunk` bytes a read, as a slow guest's console does."""

    def __init__(self, data, chunk):
        super().__init__(data)
        self.chunk = chunk

    def read1(self, size=-1):
        return super().read1(self.chunk)


class Held:
    """A pipe still open: what was written, then nothing until the follow is stopped."""

    def __init__(self, data):
        self.data, self.closed = data, threading.Event()

    def read1(self, size=-1):
        if self.data:
            data, self.data = self.data, b""
            return data
        self.closed.wait(10)
        return b""


class FakeProcess:
    """`docker logs --follow`: the stream it gives, its exit code, and whether it was still running when stopped."""

    def __init__(self, data=b"", running=False, chunk=None, code=0, hangs=False):
        if running:
            self.stdout = Held(data)
        else:
            self.stdout = Chunked(data, chunk) if chunk else io.BytesIO(data)
        self.running, self.code, self.hangs = running, code, hangs
        self.terminated = self.killed = self.waited = False

    def poll(self):
        return None if self.running else self.code

    def terminate(self):
        self.terminated = True
        if not self.hangs:
            self.running = False
            self.stdout.closed.set()

    def kill(self):
        self.killed = True

    def wait(self, timeout=None):
        self.waited = True
        if self.hangs and self.running:
            raise soak_vm_logs.subprocess.TimeoutExpired("docker logs", timeout)
        return self.code


class Spawner:
    def __init__(self, streams):
        self.streams, self.calls = dict(streams), []

    def __call__(self, args, env):
        self.calls.append((list(args), env))
        stream = self.streams[args[-1]]
        if isinstance(stream, BaseException):
            raise stream
        return stream


def lines(name, count):
    return b"".join(b"%s %04d\n" % (name.encode(), n) for n in range(count))


def body(text):
    """A one-VM-host file's text after its header line."""
    return text.split("\n", 1)[1]


class Case(unittest.TestCase):
    def setUp(self):
        self.out = Path(tempfile.mkdtemp())
        self.addCleanup(shutil.rmtree, self.out, True)
        self.asked = []
        writes = mock.patch.object(soak_vm_logs, "write", lambda path, text: path.write_text(text))
        writes.start()
        self.addCleanup(writes.stop)

    def live(self, identity):
        self.asked.append(identity)

    def logs(self, streams, live=None, **caps):
        return soak_vm_logs.VmLogs(ENV, self.out, live or self.live, spawn=Spawner(streams), **caps)

    @staticmethod
    def ended(logs, conversation="conv-a", index=-1):
        follower = logs.followed[conversation][index]
        if follower.thread is not None:
            follower.thread.join(timeout=10)
        return follower

    def files(self):
        return {path.name: path.read_text() for path in self.out.iterdir() if path.is_file()}

    def on_disk(self):
        return sum(path.stat().st_size for path in self.out.rglob("*") if path.is_file())

    def saved(self, logs):
        logs.save()
        return self.files()


class FollowTests(Case):
    def test_a_microvm_host_is_followed_once_from_its_start_and_a_docker_runtime_not_at_all(self):
        logs = self.logs({"vm1": FakeProcess(b"runtime up\n")})
        logs.follow("conv-a", record("vm1"))
        logs.follow("conv-a", record("vm1"))
        logs.follow("conv-b", record("docker1", backend=None))
        logs.follow("conv-c", record("docker2", backend="docker"))
        self.assertEqual(logs.spawn.calls, [(["docker", "logs", "--follow", "--since", "0", "vm1"], ENV)])
        self.assertEqual(logs.conversations(), {"conv-a"})

    def test_the_log_is_kept_after_the_vm_host_is_gone_with_each_replacement_in_order(self):
        logs = self.logs({"vm1": FakeProcess(b"first guest\nsandbox exited: 0\n"),
                          "vm2": FakeProcess(b"second guest\n", running=True)})
        logs.follow("conv-a", record("vm1"))
        self.ended(logs)
        logs.follow("conv-a", record("vm2"))
        files = self.saved(logs)
        self.assertEqual(list(files), ["runtime-conv-a.log"])
        text = files["runtime-conv-a.log"]
        self.assertLess(text.index("== VM host vm1"), text.index("sandbox exited: 0"))
        self.assertLess(text.index("sandbox exited: 0"), text.index("== VM host vm2"))
        self.assertIn("second guest", text)

    def test_the_kept_log_is_redacted_as_the_docker_lanes(self):
        logs = self.logs({"vm1": FakeProcess("connecting with {}\n".format(SECRET).encode())})
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertNotIn(SECRET, text)
        self.assertIn("[REDACTED]", text)

    def test_the_reader_runs_beside_the_soak_not_in_its_way(self):
        before = threading.active_count()
        logs = self.logs({"vm1": FakeProcess(b"x\n", running=True)})
        logs.follow("conv-a", record("vm1"))
        self.saved(logs)
        self.assertEqual(threading.active_count(), before, "every reader thread ends when the logs are saved")


class BoundTests(Case):
    def test_an_ended_vm_hosts_tail_goes_to_disk_and_leaves_memory_at_once(self):
        logs = self.logs({"vm1": FakeProcess(b"guest line\nsandbox exited: 1\n")})
        logs.follow("conv-a", record("vm1"))
        follower = self.ended(logs)
        self.assertEqual(bytes(follower.data), b"", "nothing of an ended VM host stays in memory")
        parts = [path.read_text() for path in self.out.rglob("*") if path.is_file()]
        self.assertEqual(len(parts), 1, parts)
        self.assertIn("sandbox exited: 1", parts[0])

    def test_a_vm_host_keeps_its_last_two_mib_from_a_whole_line(self):
        self.assertEqual(soak_vm_logs.VM_HOST_CAP, 2 * 1024 * 1024)
        logs = self.logs({"vm1": FakeProcess(lines("vm1", 500), chunk=7)}, host_cap=95)
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertLessEqual(len(body(text).encode()), 95)
        self.assertTrue(body(text).startswith("vm1 "), body(text)[:20])
        self.assertTrue(text.endswith("vm1 0499\n"), text[-20:])
        self.assertIn("== VM host vm1: followed from its start, cut to its last bytes", text)

    def test_while_running_a_follower_holds_at_most_its_cap_and_keeps_what_fits(self):
        logs = self.logs({"vm1": FakeProcess(lines("vm1", 500), chunk=3, running=False)}, host_cap=100)
        seen = []
        real = soak_vm_logs.Follower.take

        def take(follower, chunk):
            real(follower, chunk)
            seen.append(len(follower.data))
        with mock.patch.object(soak_vm_logs.Follower, "take", take):
            logs.follow("conv-a", record("vm1"))
            self.ended(logs)
        self.assertLessEqual(max(seen), 100)
        self.assertGreaterEqual(min(seen[100:]), 88, "after a cut, small reads keep every line that fits")

    def test_all_vm_logs_stay_within_the_total_keeping_the_newest_with_one_note(self):
        self.assertEqual(soak_vm_logs.TOTAL_CAP, 512 * 1024 * 1024)
        names = ["vm{}".format(n) for n in range(1, 7)]
        logs = self.logs({name: FakeProcess(lines(name, 8)) for name in names}, total_cap=300)
        for n, name in enumerate(names, 1):
            conversation = "conv-a" if n % 2 else "conv-b"
            logs.follow(conversation, record(name))
            self.ended(logs, conversation)
            self.assertLessEqual(self.on_disk(), 300, "within the total on disk while the soak runs")
        files = self.saved(logs)
        everything = "".join(files.values())
        self.assertIn("vm6 0007", everything)
        self.assertIn("vm5 0007", everything)
        self.assertNotIn("vm1 0000", everything)
        note = files["vm-logs-dropped.log"]
        self.assertIn("within 300 bytes", note)
        self.assertIn("conv-a vm1", note)
        self.assertNotIn("vm6", note)
        self.assertTrue(files["runtime-conv-a.log"].startswith("[earlier VM hosts' logs dropped"),
                        files["runtime-conv-a.log"][:80])
        self.assertLessEqual(self.on_disk(), 300 + len(note.encode()) + 2 * 120)
        self.assertEqual([path for path in self.out.iterdir() if path.is_dir()], [], "no part files left")

    def test_the_total_is_said_in_mib_at_its_real_size(self):
        self.assertEqual(soak_vm_logs.size_words(512 * 1024 * 1024), "512 MiB")
        self.assertEqual(soak_vm_logs.size_words(300), "300 bytes")

    def test_without_drops_there_is_no_note(self):
        logs = self.logs({"vm1": FakeProcess(b"guest\n")})
        logs.follow("conv-a", record("vm1"))
        self.assertEqual(sorted(self.saved(logs)), ["runtime-conv-a.log"])


class CutTests(Case):
    def test_a_cut_inside_one_long_line_never_keeps_part_of_a_secret(self):
        stream = b"a" * 20 + SECRET.encode() + b"\nnext line\n"
        logs = self.logs({"vm1": FakeProcess(stream, chunk=7)}, host_cap=15)
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        for tail in ("word", "gres", "ostgres"):
            self.assertNotIn(tail, text)
        self.assertEqual(body(text), "next line\n")

    def test_a_guest_that_dies_inside_a_long_line_leaves_no_part_of_it(self):
        logs = self.logs({"vm1": FakeProcess(b"a" * 20 + SECRET.encode(), chunk=7)}, host_cap=15)
        logs.follow("conv-a", record("vm1"))
        self.assertEqual(body(self.saved(logs)["runtime-conv-a.log"]), "")

    def test_the_rest_of_a_cut_line_arriving_later_is_dropped_too(self):
        secret = SECRET.encode()
        stream = b"a" * 10 + secret[:15] + secret[15:] + b"\nok\n"
        logs = self.logs({"vm1": FakeProcess(stream, chunk=25)}, host_cap=20)
        logs.follow("conv-a", record("vm1"))
        self.assertEqual(body(self.saved(logs)["runtime-conv-a.log"]), "ok\n")


class EndTests(Case):
    def test_a_follow_that_ends_with_an_error_says_so_and_the_live_log_is_kept_too(self):
        logs = self.logs({"vm1": FakeProcess(b"early text\n", code=1)},
                         live=lambda identity: "live text of " + identity + "\n")
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertIn("== VM host vm1: the follow ended early (exit 1)", text)
        self.assertNotIn("followed from its start", text)
        self.assertIn("early text", text)
        self.assertIn("live text of vm1", text)

    def test_the_live_log_added_is_within_the_vm_hosts_cap_too(self):
        logs = self.logs({"vm1": FakeProcess(lines("vm1", 5), code=1)},
                         live=lambda identity: lines("own", 400).decode(), host_cap=100)
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertLessEqual(len(body(text).encode()), 100)
        self.assertTrue(text.endswith("own 0399\n"), text[-20:])

    def test_a_follow_that_ended_with_its_vm_host_needs_no_live_log(self):
        logs = self.logs({"vm1": FakeProcess(b"guest\n", code=0)})
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertEqual(self.asked, [])
        self.assertIn("followed from its start", text)

    def test_a_follow_the_soak_stopped_is_not_one_that_ended_early(self):
        logs = self.logs({"vm1": FakeProcess(b"guest\n", running=True, code=143)})
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertIn("== VM host vm1: followed from its start", text)
        self.assertNotIn("ended early", text)
        self.assertEqual(self.asked, [])

    def test_a_follower_that_never_started_keeps_the_live_log_instead(self):
        logs = self.logs({"vm1": OSError(11, "Resource temporarily unavailable")},
                         live=lambda identity: "live text of " + identity + "\n")
        logs.follow("conv-a", record("vm1"))
        text = self.saved(logs)["runtime-conv-a.log"]
        self.assertIn("== VM host vm1: its log couldn't be followed: ", text)
        self.assertIn("Resource temporarily unavailable", text)
        self.assertIn("live text of vm1", text)

    def test_saving_stops_a_follower_still_running_and_leaves_an_ended_one(self):
        ended, running = FakeProcess(b"a\n"), FakeProcess(b"b\n", running=True)
        logs = self.logs({"vm1": ended, "vm2": running})
        logs.follow("conv-a", record("vm1"))
        logs.follow("conv-b", record("vm2"))
        self.saved(logs)
        self.assertFalse(ended.terminated)
        self.assertTrue(running.terminated and running.waited)

    def test_one_conversation_that_cannot_be_written_or_stopped_never_costs_the_others(self):
        logs = self.logs({"vm1": FakeProcess(b"a\n", running=True, hangs=True), "vm2": FakeProcess(b"b\n")})
        logs.follow("conv-a", record("vm1"))
        logs.follow("conv-b", record("vm2"))
        self.ended(logs, "conv-b")
        real = soak_vm_logs.write

        def write(path, text):
            if "conv-a" in path.name:
                raise OSError(28, "No space left on device")
            real(path, text)
        with mock.patch.object(soak_vm_logs, "write", write):
            with self.assertRaises((OSError, soak_vm_logs.subprocess.TimeoutExpired)):
                logs.save()
        self.assertIn("b\n", self.files()["runtime-conv-b.log"])


class FailureTests(Case):
    def test_a_vm_host_log_that_cannot_be_read_keeps_the_followed_text_with_a_note(self):
        def live(identity):
            raise AuditError("container log exceeded its cap")
        logs = self.logs({"vm1": FakeProcess(b"early text\n", code=1), "vm2": FakeProcess(b"other\n")}, live=live)
        logs.follow("conv-a", record("vm1"))
        logs.follow("conv-b", record("vm2"))
        files = self.saved(logs)
        self.assertIn("early text", files["runtime-conv-a.log"])
        self.assertIn("its own log couldn't be read: container log exceeded its cap", files["runtime-conv-a.log"])
        self.assertIn("other", files["runtime-conv-b.log"])

    def test_a_part_that_cannot_be_written_while_running_is_written_at_the_end(self):
        real, refused = soak_vm_logs.write, []

        def write(path, text):
            if path.parent.name == soak_vm_logs.PARTS and not refused:
                refused.append(path)
                raise OSError(28, "No space left on device")
            real(path, text)
        logs = self.logs({"vm1": FakeProcess(b"guest line\n")})
        with mock.patch.object(soak_vm_logs, "write", write):
            logs.follow("conv-a", record("vm1"))
            follower = self.ended(logs)
            self.assertEqual(len(refused), 1)
            self.assertEqual(bytes(follower.data), b"guest line\n", "kept in memory until it is on disk")
            with self.assertRaises(OSError):
                logs.save()
        self.assertIn("guest line", self.files()["runtime-conv-a.log"])

    def test_any_error_writing_a_part_on_a_reader_thread_is_raised_by_the_save(self):
        real = soak_vm_logs.write

        def write(path, text):
            if path.parent.name == soak_vm_logs.PARTS:
                raise AuditError("a fixture failure of any kind")
            real(path, text)
        logs = self.logs({"vm1": FakeProcess(b"guest line\n")})
        with mock.patch.object(soak_vm_logs, "write", write):
            logs.follow("conv-a", record("vm1"))
            self.ended(logs)
            self.assertEqual(len(logs.failures), 1, "recorded, not lost with the reader thread")
            with self.assertRaises(AuditError):
                logs.save()

    def test_a_join_that_fails_keeps_the_parts_and_says_where(self):
        logs = self.logs({"vm1": FakeProcess(b"guest line\n")})
        logs.follow("conv-a", record("vm1"))
        self.ended(logs)
        real = soak_vm_logs.write

        def write(path, text):
            if path.name == "runtime-conv-a.log":
                raise OSError(28, "No space left on device")
            real(path, text)
        printed = io.StringIO()
        with mock.patch.object(soak_vm_logs, "write", write), mock.patch("sys.stdout", printed):
            with self.assertRaises(OSError):
                logs.save()
        parts = list((self.out / soak_vm_logs.PARTS).iterdir())
        self.assertEqual(len(parts), 1)
        self.assertIn("guest line", parts[0].read_text())
        self.assertIn(str(self.out / soak_vm_logs.PARTS), printed.getvalue())


class StackTests(unittest.TestCase):
    def stack(self, out, inspected):
        stack = soak_stack.Stack.__new__(soak_stack.Stack)
        stack.output, stack.env = Path(out), {}
        stack.gateway, stack.model = None, None
        stack.runtimes = {}
        stack.sandbox_ids = lambda conversation: [inspected["Id"]]
        stack.inspect = lambda identity: inspected
        stack.vm_logs = mock.Mock()
        stack.vm_logs.conversations.return_value = set()
        return stack

    def test_the_stack_makes_its_vm_logs_in_its_output_with_its_live_log(self):
        with tempfile.TemporaryDirectory() as out:
            with mock.patch.object(soak_stack.soak_vm_logs, "VmLogs") as made:
                stack = soak_stack.Stack(Path(out) / "installation", {}, Path(out))
        made.assert_called_once_with(stack.env, Path(out), stack.live_log)

    def test_a_recorded_sandbox_is_handed_to_the_vm_log_follower(self):
        with tempfile.TemporaryDirectory() as out:
            stack = self.stack(out, record("vm1"))
            stack.sandbox("conv-a")
        stack.vm_logs.follow.assert_called_once_with("conv-a", record("vm1"))

    def test_a_replacement_is_handed_to_it_too(self):
        with tempfile.TemporaryDirectory() as out:
            stack = self.stack(out, record("vm2"))
            self.assertEqual(stack.replacement("conv-a", "vm1"), "vm2")
        stack.vm_logs.follow.assert_called_once_with("conv-a", record("vm2"))

    def test_saving_keeps_the_followed_log_and_never_overwrites_it_with_the_live_containers(self):
        with tempfile.TemporaryDirectory() as out:
            stack = self.stack(out, record("vm1"))
            stack.runtimes = {"conv-a": "vm1", "conv-b": "docker1"}
            stack.vm_logs.conversations.return_value = {"conv-a"}
            stack.exists = lambda identity: True
            stack.logs = lambda identity, since="0": "docker logs of " + identity
            with mock.patch.object(soak_stack.compose, "write", lambda path, text: path.write_text(text)):
                stack.save_logs()
            stack.vm_logs.save.assert_called_once_with()
            self.assertEqual(sorted(path.name for path in Path(out).iterdir()), ["runtime-conv-b.log"])

    def test_a_failure_saving_the_vm_logs_never_costs_the_gateways_and_the_docker_runtimes(self):
        with tempfile.TemporaryDirectory() as out:
            stack = self.stack(out, record("vm1"))
            stack.gateway = "g" * 12
            stack.runtimes = {"conv-a": "vm1", "conv-b": "docker1"}
            stack.vm_logs.conversations.return_value = {"conv-a"}
            stack.vm_logs.save.side_effect = OSError(28, "No space left on device")
            stack.exists = lambda identity: True
            stack.logs = lambda identity, since="0": "docker logs of " + identity
            with mock.patch.object(soak_stack.compose, "write", lambda path, text: path.write_text(text)):
                with self.assertRaises(OSError):
                    stack.save_logs()
            self.assertEqual(sorted(path.name for path in Path(out).iterdir()), ["gateway.log", "runtime-conv-b.log"])

    def test_the_live_log_is_the_containers_own_while_it_exists(self):
        with tempfile.TemporaryDirectory() as out:
            stack = self.stack(out, record("vm1"))
            stack.exists = lambda identity: identity == "vm1"
            stack.logs = lambda identity, since="0": "docker logs of " + identity
            self.assertEqual(stack.live_log("vm1"), "docker logs of vm1")
            self.assertIsNone(stack.live_log("gone"))


if __name__ == "__main__":
    unittest.main()
