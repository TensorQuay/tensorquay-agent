"""SOAK-005's link cuts on microVMs: they wait for a quiet task, last longer than a runtime may go unheard, and are over
only when the runtime has finished a step after them."""
import json
import subprocess
from pathlib import Path
import types
import unittest
from unittest import mock

import soak
import soak_stack
import soak_vm_cuts
from soak_audit import AuditError, require
from soak_chaos import restart_times, schedule
from soak_disruptions import (GLOBAL, KINDS, LONGEST_CUT, RECOVERY, backend_kinds, disruptions, link_slots, slot_backend,
                              vm_slots)

DAY, HOUR = 86400, 3600
ADDRESS = {"microvms": "192.0.2.43"}


def plan(seed=731, seconds=DAY, rehearsal=False, backend="beside"):
    return disruptions(seed, seconds, rehearsal, 8, restart_times(seconds, rehearsal), kinds=backend_kinds(backend),
                       cut_slots=link_slots(backend, 8), vm_cut_slots=vm_slots(backend, 8))


class Plan(unittest.TestCase):
    def cuts(self, **options):
        return [fault for fault in plan(**options) if fault["kind"] == "vm_link_cut"]

    def test_only_microvm_slots_get_them_and_a_docker_run_none(self):
        self.assertTrue({cut["target"] for cut in self.cuts()} <= {1, 3, 5, 7})
        self.assertEqual({slot_backend("beside", slot) for slot in vm_slots("beside", 8)}, {"firecracker"})
        self.assertIn("vm_link_cut", backend_kinds("firecracker"))
        self.assertNotIn("vm_link_cut", backend_kinds("docker"))
        self.assertTrue(self.cuts(backend="firecracker", seconds=8 * HOUR))

    def test_each_kind_has_its_own_longest_cut(self):
        self.assertEqual(LONGEST_CUT, {"link_cut": 60, "vm_link_cut": 100})
        for fault in plan():
            if fault["kind"] in LONGEST_CUT:
                self.assertLessEqual(fault["seconds"], LONGEST_CUT[fault["kind"]])
        with mock.patch.dict(LONGEST_CUT, link_cut=100):
            self.assertGreater(max(fault["seconds"] for fault in plan() if fault["kind"] == "link_cut"), 60)

    def test_two_of_three_cuts_outlast_the_silence_whatever_the_seed(self):
        for seed in range(700, 760):
            lengths = [cut["seconds"] for cut in self.cuts(seed=seed)]
            long = [seconds for seconds in lengths if seconds >= soak_vm_cuts.SILENCE_SECONDS]
            with self.subTest(seed=seed):
                self.assertGreaterEqual(len(long), 2 * (len(lengths) // 3))
                self.assertLess(len(long), len(lengths), "a short cut, whose old link may live on, is tried too")
                # Room for tasks that never fall quiet, up to half of them.
                self.assertGreaterEqual(len(long), 1.5 * soak_vm_cuts.enough(24, False))
        self.assertEqual(len(self.cuts()), 24)
        self.assertEqual(sum(cut["seconds"] >= soak_vm_cuts.SILENCE_SECONDS for cut in self.cuts()), 16)

    def test_each_cut_is_30_to_100_seconds_and_its_message_falls_into_it(self):
        for cut in (cut for seed in range(700, 760) for cut in self.cuts(seed=seed)):
            self.assertTrue(30 <= cut["seconds"] <= 100, cut)
            self.assertTrue(5 <= cut["message_after"] <= cut["seconds"] - 5, cut)

    def test_a_soak_whose_plan_has_too_few_long_cuts_doesnt_start(self):
        def started(cuts, **options):
            options = {"hours": 24, "rehearsal": False, "conversations": 8, "reconnect_only": False, "backend": "beside",
                       "exclude": [], "seed": 731, **options}
            with mock.patch.object(soak, "disruptions", lambda *_, **__: [
                    {"kind": "vm_link_cut", "at": 3000 * (n + 1), "target": 1, "seconds": 70, "message_after": 9}
                    for n in range(cuts)]):
                return soak.Soak(types.SimpleNamespace(), types.SimpleNamespace(**options))
        with self.assertRaisesRegex(AuditError, "7 long cuts on microVMs, 8 needed"):
            started(7)
        started(8)
        started(0, rehearsal=True)
        started(0, exclude=["vm_link_cut"])

    def test_the_other_faults_of_a_seed_stay_where_they_were(self):
        # No draw of the new kind comes before another kind's, so earlier runs of a seed stay comparable.
        old = disruptions(731, DAY, False, 8, restart_times(DAY, False), cut_slots=link_slots("beside", 8),
                          kinds=tuple(kind for kind in KINDS if kind != "disk_full"))
        self.assertEqual([fault for fault in plan() if fault["kind"] != "vm_link_cut"], old)

    def test_the_wait_and_the_cut_keep_clear_of_every_other_fault_of_the_slot_and_of_the_stack(self):
        restarts = restart_times(DAY, False)
        faults = schedule(731, DAY, slots=8, restarts=restarts, disruptions=plan())
        for cut in (fault for fault in faults if fault["kind"] == "vm_link_cut"):
            start, end = cut["at"], cut["at"] + cut["seconds"] + RECOVERY["vm_link_cut"]
            self.assertGreaterEqual(RECOVERY["vm_link_cut"], soak_vm_cuts.IDLE_SECONDS + soak.WITNESS_SECONDS)
            for other in faults:
                if other is cut or other["kind"] == "client_sse":
                    continue
                if other["kind"] in GLOBAL + ("gateway_restart",) or other["target"] == cut["target"]:
                    self.assertFalse(start < other["at"] + other.get("seconds", other.get("pause_seconds", 0))
                                     and other["at"] < end, (cut, other))
        self.assertEqual({fault["target"] for fault in faults if fault["kind"] == "runtime_link"}, set(range(8)))

    def test_a_rehearsal_has_one_that_outlasts_the_silence(self):
        cuts = self.cuts(seconds=300, rehearsal=True)
        self.assertEqual(len(cuts), 1)
        self.assertGreaterEqual(cuts[0]["seconds"], soak_vm_cuts.SILENCE_SECONDS)


class Cut(unittest.TestCase):
    def setUp(self):
        self.clock = 1000.0
        for name in ("monotonic", "time"):
            patch = mock.patch.object(soak.time, name, lambda: self.clock)
            patch.start()
            self.addCleanup(patch.stop)

    def driver(self, *, active=None, seconds=80, rehearsal=False, back=None, replaced=False):
        driver = soak.Soak.__new__(soak.Soak)
        driver.options = types.SimpleNamespace(rehearsal=rehearsal, rotate_after=None, model="fake", backend="beside")
        driver.started, driver.conversations = 900.0, ["even", "odd"]
        driver.audits = [types.SimpleNamespace(active=None, started=3, step_times=[1.0, 2.0], fault=mock.Mock(),
                                               needs_completion=lambda: False, disk_resumes=[]) for _ in range(2)]
        driver.audits[1].active = active
        driver.sent, driver.recovered, driver.probed = [3, 3], set(), {}
        driver.clients = [types.SimpleNamespace(snapshots=5, io_times=[], receipts=types.SimpleNamespace(last_seq=70,
                                                last_ts=1.0)) for _ in range(4)]
        driver.progress = [types.SimpleNamespace(completed=0)] * 2
        driver.database_windows, driver.disk_windows, driver.faults, driver.pending = [], [], [], []
        self.events = []

        def sandbox(conversation):
            soak.require(not replaced or not any(event[0] == "restore" for event in self.events),
                         "a healthy runtime was replaced")
        driver.stack = types.SimpleNamespace(
            paused={}, sandbox=sandbox,
            cut_link=lambda conversation: self.events.append(("cut", conversation)) or
            {"container": "c", "networks": dict(ADDRESS)},
            restore_link=lambda conversation: self.events.append(("restore", conversation)) or back or dict(ADDRESS),
            logs=lambda *_: "runtime link disconnected; durable frames await replay\n")
        driver.logged = []
        driver.log = lambda kind, **fields: driver.logged.append((kind, fields))

        def submit(index):
            self.events.append(("message", index, self.clock))
            driver.sent[index] += 1
        driver.submit = submit
        driver.inject({"kind": "vm_link_cut", "target": 1, "at": 100, "seconds": seconds, "message_after": 30})
        return driver

    def turn(self, driver, seconds=0):
        self.clock += seconds
        driver.witnesses()
        driver.replenish(False)

    def kinds(self):
        return [event[0] for event in self.events if event[1] in (1, "odd")]

    def test_it_waits_for_the_run_to_end_and_sends_nothing_new_meanwhile(self):
        driver = self.driver(active="run-1")
        self.turn(driver, 200)
        self.assertEqual(self.kinds(), [], "the run goes on: no cut, no message")
        driver.audits[1].active = None
        self.turn(driver, 5)
        self.assertEqual(self.kinds(), ["cut"])
        fault = driver.faults[0]
        self.assertTrue(fault["idle"])
        # Its clock starts when the network goes, so every limit after it follows the cut's own length.
        self.assertEqual((fault["timestamp"], fault["deadline"]), (1205.0, 1205.0 + 80 + soak.WITNESS_SECONDS))
        driver.audits[1].fault.assert_called_once_with("vm_link_cut", 70)
        self.assertEqual([fields["fault"]["cut"]["networks"] for kind, fields in driver.logged if kind == "fault"],
                         [ADDRESS], "recorded once, when the network went")

    def test_the_other_slots_go_on_meanwhile(self):
        self.turn(self.driver(active="run-1"), 1)
        self.assertEqual([event[1] for event in self.events if event[0] == "message"], [0])

    def test_a_task_that_never_falls_quiet_is_cut_all_the_same_and_counted_as_busy(self):
        driver = self.driver(active="run-1")
        self.turn(driver, soak_vm_cuts.IDLE_SECONDS - 1)
        self.assertEqual(self.kinds(), [])
        self.turn(driver, 1)
        self.assertEqual(self.kinds(), ["cut"])
        self.assertFalse(driver.faults[0]["idle"])

    def test_one_message_is_sent_during_the_cut_and_the_link_comes_back_at_its_end(self):
        driver = self.driver()
        self.turn(driver)
        self.turn(driver, 29)
        self.assertEqual(self.kinds(), ["cut"])
        self.clock += 1
        driver.witnesses()  # the cut's own message, not the slot's next one
        self.assertEqual(self.kinds(), ["cut", "message"])
        self.turn(driver, 40)
        self.assertEqual(self.kinds(), ["cut", "message"])
        self.turn(driver, 10)
        self.assertEqual(self.kinds(), ["cut", "message", "restore"])

    def restored(self, **options):
        driver = self.driver(**options)
        for seconds in (0, 30, 50):
            self.turn(driver, seconds)
        return driver

    def test_only_a_step_the_runtime_finished_afterwards_shows_that_it_is_back(self):
        # The message itself makes events, a page can load again, and the runtime's log says "disconnected": none of
        # them came over a new link.
        driver = self.restored()
        for client in driver.clients:
            client.snapshots, client.receipts.last_seq, client.receipts.last_ts = 9, 99, self.clock + 1
        self.turn(driver, 2)
        self.assertEqual(len(driver.pending), 1)
        driver.audits[1].step_times.append(0.0)  # a microVM's own clock may be behind: counted, not compared
        self.turn(driver, 1)
        self.assertEqual(driver.pending, [])
        self.assertIn(("fault_witness", {"fault_kind": "vm_link_cut", "target": 1}), driver.logged)

    def test_a_microvm_that_never_links_up_again_fails(self):
        driver = self.restored()
        self.turn(driver, soak.WITNESS_SECONDS - 1)
        with self.assertRaisesRegex(AuditError, "no reconnect/replay witness"):
            self.turn(driver, 2)

    def test_a_replaced_sandbox_or_another_address_fails(self):
        driver = self.restored(replaced=True)
        driver.audits[1].step_times.append(0.0)
        with self.assertRaisesRegex(AuditError, "replaced"):
            self.turn(driver, 1)
        with self.assertRaisesRegex(AuditError, "another address"):
            self.restored(back={"microvms": "192.0.2.44"})

    def test_in_a_rehearsal_no_other_fault_comes_during_it_nor_it_during_a_fault_of_the_whole_stack(self):
        driver = self.driver(rehearsal=True)
        outage = {"kind": "db_outage", "target": None}
        self.assertFalse(soak_vm_cuts.holds_others(driver.pending, rehearsal=True))
        driver.pending.append(outage)
        self.assertFalse(soak_vm_cuts.advance(driver, driver.pending[0], soak.WITNESS_SECONDS))
        self.assertEqual(self.kinds(), [])
        driver.pending.remove(outage)
        self.turn(driver)
        self.assertTrue(soak_vm_cuts.holds_others(driver.pending, rehearsal=True))
        self.assertFalse(soak_vm_cuts.holds_others(driver.pending, rehearsal=False), "a full run's plan keeps them apart")


    def injected(self, rehearsal):
        """The kinds the soak's own loop injects in one round while a microVM's network is cut."""
        driver, injected = self.driver(rehearsal=rehearsal), []
        self.turn(driver)
        driver.seconds, driver.plan = 300, [{"at": 0, "kind": "gateway_restart"}]
        driver.stack.output = Path("/nonexistent")  # no `end-now` in it
        driver.mix = types.SimpleNamespace(options=types.SimpleNamespace(on=False), start=mock.Mock(), begin=mock.Mock(),
                                           check=mock.Mock())
        driver.poll = driver.io_recoveries = driver.store_recoveries = driver.measure = driver.collect_logs = mock.Mock()
        driver.inject = lambda fault: injected.append(fault["kind"])
        with mock.patch.object(soak.time, "sleep", side_effect=InterruptedError), self.assertRaises(InterruptedError):
            driver.exercise()
        return injected

    def test_the_loop_holds_a_rehearsals_next_fault_back_during_a_cut(self):
        self.assertEqual(self.injected(rehearsal=True), [])
        self.assertEqual(self.injected(rehearsal=False), ["gateway_restart"])


class LongDockerCut(unittest.TestCase):
    def back(self, seconds, steps_after):
        driver = soak.Soak.__new__(soak.Soak)
        driver.conversations, driver.audits = ["even"], [types.SimpleNamespace(step_times=[1.0])]
        driver.clients = [types.SimpleNamespace(snapshots=5, receipts=types.SimpleNamespace(last_seq=7, last_ts=1.0))] * 2
        driver.stack = types.SimpleNamespace(restore_link=lambda _: dict(ADDRESS), logs=lambda *_:
                                             "runtime link disconnected; durable frames await replay\n")
        fault = {"kind": "link_cut", "target": 0, "seconds": seconds, "restored": None, "resume_at": 0.0,
                 "timestamp": 0.0, "cut": {"container": "c", "networks": dict(ADDRESS)}}
        driver.link_back(fault)
        driver.audits[0].step_times += [2.0] * steps_after
        return driver.link_back(fault)

    def test_the_runtimes_disconnected_line_isnt_enough_for_a_long_one(self):
        self.assertTrue(self.back(60, 0))
        self.assertFalse(self.back(61, 0))
        self.assertTrue(self.back(61, 1))

    def test_a_docker_cut_past_60_seconds_needs_a_finished_step_too(self):
        audit = types.SimpleNamespace(step_times=[1.0])
        self.assertFalse(soak_vm_cuts.needs_step({"kind": "link_cut", "seconds": 60}))
        self.assertTrue(soak_vm_cuts.needs_step({"kind": "link_cut", "seconds": 61}))
        self.assertFalse(soak_vm_cuts.stepped({"steps": 1}, audit))
        audit.step_times.append(2.0)
        self.assertTrue(soak_vm_cuts.stepped({"steps": 1}, audit))


class Summary(unittest.TestCase):
    def cut(self, seconds, idle):
        return {"kind": "vm_link_cut", "target": 1, "seconds": seconds, "idle": idle}

    def test_a_long_run_needs_a_third_of_its_hours_in_long_cuts_of_quiet_microvms(self):
        faults = [self.cut(90, False), self.cut(64, True), {"kind": "link_cut", "seconds": 60}]
        self.assertEqual(soak_vm_cuts.summary(faults), {"cuts": 2, "quiet": 1, "quiet_past_the_silence": 0,
                                                        "longest_quiet_seconds": 64})
        self.assertEqual([soak_vm_cuts.enough(hours, False) for hours in (2, 4, 8, 24)], [0, 0, 2, 8])
        self.assertEqual(soak_vm_cuts.enough(24, True), 0)
        faults += [self.cut(65, True)] * 7
        with self.assertRaisesRegex(AuditError, "7 quiet microVMs' links were cut for 65 s or more, 8 needed"):
            soak_vm_cuts.check(faults, needed=8)
        soak_vm_cuts.check(faults, needed=0)
        soak_vm_cuts.check(faults + [self.cut(65, True)], needed=8)

    def test_the_soaks_own_verdict_asks_for_it(self):
        def judged(**options):
            driver = soak.Soak.__new__(soak.Soak)
            driver.options = types.SimpleNamespace(**options)
            driver.mix, driver.poll = types.SimpleNamespace(end=mock.Mock()), mock.Mock()
            driver.finished, driver.slots, driver.plan, driver.kinds = [], 0, [], {"vm_link_cut"}
            driver.faults, driver.orphans = [self.cut(40, True)], mock.Mock(side_effect=InterruptedError)
            driver.verify()
        with self.assertRaisesRegex(AuditError, "0 quiet microVMs' links .* 8 needed"):
            judged(hours=24, rehearsal=False)
        for options in ({"hours": 24, "rehearsal": True}, {"hours": 2, "rehearsal": False}):
            with self.subTest(options), self.assertRaises(InterruptedError):
                judged(**options)



class Engine:
    """Docker's shared network as far as a cut needs it: the lowest free address goes to whoever asks next."""

    def __init__(self):
        self.addresses, self.calls, self.refuse = {"gateway": "192.0.2.2"}, [], None

    def free(self):
        return next(address for address in map("192.0.2.{}".format, range(3, 250))
                    if address not in self.addresses.values())

    def join(self, container, address=None):
        if address in self.addresses.values():
            raise subprocess.CalledProcessError(1, "docker", stderr="Address already in use")
        self.addresses[container] = address or self.free()

    def __call__(self, arguments, env=None, capture=False, timeout=90):
        self.calls.append(arguments)
        verb, out = arguments[1:3], ""
        address = arguments[arguments.index("--ip") + 1] if "--ip" in arguments else None
        if self.refuse and self.refuse in arguments:
            raise subprocess.CalledProcessError(125, "docker", stderr="refused")
        if verb == ["network", "disconnect"]:
            self.addresses.pop(arguments[-1])
        elif verb == ["network", "connect"]:
            self.join(arguments[-1], address)
        elif verb[0] == "run":
            self.join("holder", address)
            out = "f" * 64
        elif verb == ["rm", "--force"]:
            require(set(arguments[3:]) == {"f" * 64}, "only the holder goes")
            self.addresses.pop("holder", None)
        elif verb == ["network", "inspect"]:
            out = json.dumps([{"Containers": {name: {"Name": "name-of-" + name, "IPv4Address": address + "/24"}
                                              for name, address in self.addresses.items()}}])
        elif verb[0] == "ps":
            out = "f" * 64 if "holder" in self.addresses else ""
        return types.SimpleNamespace(stdout=out + "\n", stderr="")


# Found on 31 Dec 2026, 10.7 h into a run: a cut frees its address, a new task's microVM took it, and the cut one couldn't
# have it back.
class HeldAddress(unittest.TestCase):
    def stack(self, network="tqa-x-vm"):
        engine = Engine()
        stack = soak_stack.Stack.__new__(soak_stack.Stack)
        stack.env, stack.backend = {"TQA_SANDBOX_NETWORK": "tqa-x", "COMPOSE_PROJECT_NAME": "tqa-compose-x"}, "beside"
        stack.cuts, stack.holders, stack.slow_commands, stack.on_slow = {}, {}, [], None
        engine.join("vm")
        record = lambda *_: {"Id": "vm", "Config": {"Labels": {"tqa.conversation": "task-7"}}, "NetworkSettings": {"Networks": {
            network: {"IPAddress": engine.addresses.get("vm", "")}}}}
        stack.sandbox = stack.inspect = record
        patch = mock.patch.object(soak_stack.compose, "command", engine)
        patch.start()
        self.addCleanup(patch.stop)
        return stack, engine

    def test_a_microvm_started_during_a_cut_gets_another_address_and_the_old_one_comes_back(self):
        stack, engine = self.stack()
        before = stack.cut_link("c")["networks"]
        engine.join("new task")
        self.assertNotEqual(engine.addresses["new task"], before["tqa-x-vm"])
        self.assertEqual(stack.restore_link("c"), before)
        self.assertNotIn("holder", engine.addresses)

    def test_what_holds_it_is_as_silent_as_the_cut_line_and_known_as_the_runs_own(self):
        stack, engine = self.stack()
        stack.cut_link("c")
        run = next(call for call in engine.calls if call[1] == "run")
        self.assertIn("tqa.soak.helper=tqa-compose-x", run)
        for words in (["--cap-drop", "ALL"], ["--pull", "never"], ["--cap-add", "NET_ADMIN"], ["--network", "tqa-x-vm"],
                      ["--security-opt", "no-new-privileges"]):
            self.assertEqual(run[run.index(words[0]) + 1], words[1])
        self.assertIn("--read-only", run)
        # Up, it would answer for the microVM (a reset), and the server would hear of every cut at once.
        self.assertEqual(run[-3:], ["sh", "-c", "ifconfig eth0 down && exec sleep 86400"])

    def test_a_docker_sandboxs_own_network_needs_none(self):
        stack, engine = self.stack("tqa-sbx-1")
        before = stack.cut_link("c")["networks"]
        self.assertFalse(any(call[1] == "run" for call in engine.calls))
        self.assertEqual(stack.restore_link("c"), before)

    def test_it_goes_on_every_way_out(self):
        stack, engine = self.stack()
        stack.cut_link("c")
        stack.cleanup_faults()
        self.assertEqual((stack.cuts, "holder" in engine.addresses), ({}, False))
        stack, engine = self.stack()
        stack.cut_link("c")
        stack.cleanup_helpers()
        self.assertNotIn("holder", engine.addresses)

    def test_an_address_that_cant_be_held_is_said_at_once(self):
        stack, engine = self.stack()
        engine.refuse = "run"
        with self.assertRaisesRegex(AuditError, "held: 192.0.2.3 of tqa-x-vm: nobody has it .refused"):
            stack.cut_link("c")
        engine.refuse = None
        stack.cleanup_faults()
        self.assertIn("vm", engine.addresses, "the cut one is back all the same")

    def test_who_has_the_address_is_said(self):
        stack, engine = self.stack()
        stack.cut_link("c")
        # The holder is gone too early, and a new task comes before the line is back.
        engine.addresses["new task"] = engine.addresses.pop("holder")
        self.assertNotEqual(stack.restore_link("c"), {"tqa-x-vm": "192.0.2.3"})
        self.assertEqual(stack.taken, "192.0.2.3 of tqa-x-vm: name-of-new task has it (task task-7)")
        soak_run = types.SimpleNamespace(stack=types.SimpleNamespace(restore_link=lambda _: {"n": "other"}, taken=stack.taken),
                                         conversations=["c"], audits=[types.SimpleNamespace(step_times=[])])
        fault = {"target": 0, "cut": {"networks": {"n": "one"}}, "sent_at": 1, "restored": None, "resume_at": 0}
        with self.assertRaisesRegex(AuditError, "another address .*name-of-new task has it"):
            soak_vm_cuts.advance(soak_run, fault, 1)


if __name__ == "__main__":
    unittest.main()
