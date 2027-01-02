"""SOAK-001…004: the seeded plan of gateway kills, database faults, sandbox kills and link cuts."""
import unittest

from soak_chaos import restart_times, schedule
from soak_disruptions import (GLOBAL, KINDS, RECOVERY, RESTART_AFTER, SLOT, backend_kinds, disruptions, link_slots,
                              slot_backend, vm_slots)
from soak_growth import FLOOR_MIN_LIFETIME, lifetimes
from soak_vm_cuts import IDLE_SECONDS

DAY, HOUR = 86400, 3600


def windows(plan):
    return [(fault["at"], fault["at"] + fault.get("seconds", 0) + RECOVERY[fault["kind"]]) for fault in plan]


def overlaps(first, second):
    return first[0] < second[1] and second[0] < first[1]


class Plan(unittest.TestCase):
    def plan(self, seconds=DAY, rehearsal=False, seed=731):
        return disruptions(seed, seconds, rehearsal, 8, restart_times(seconds, rehearsal))

    def test_the_same_seed_gives_the_same_plan(self):
        self.assertEqual(self.plan(), self.plan())
        self.assertNotEqual(self.plan(), self.plan(seed=732))

    def test_every_kind_occurs_in_every_run_length(self):
        for seconds, rehearsal in ((DAY, False), (2 * HOUR, False), (300, True)):
            with self.subTest(seconds=seconds, rehearsal=rehearsal):
                self.assertEqual({fault["kind"] for fault in self.plan(seconds, rehearsal)}, set(KINDS))

    def test_the_24_hour_rates_follow_the_plan(self):
        counts = {kind: sum(fault["kind"] == kind for fault in self.plan()) for kind in KINDS}
        self.assertEqual(counts["gateway_kill"], 6)
        self.assertEqual(counts["db_restart"], 8)
        self.assertEqual(counts["db_outage"], 4)
        self.assertEqual(counts["db_crash"], 2)
        self.assertGreaterEqual(counts["sandbox_kill"], 90)
        self.assertGreaterEqual(counts["link_cut"], 40)
        self.assertGreaterEqual(counts["engine_stall"], 15)
        self.assertEqual(counts["disk_full"], 6)
        actions = {fault["action"] for fault in self.plan() if fault["kind"] == "engine_stall"}
        self.assertEqual(actions, {"hold", "error", "drop"})

    def test_nothing_stops_the_gateway_in_the_first_12_hours_so_they_are_one_lifetime(self):
        """The whole plan beside Docker, as the 24 h run makes it: its growth is judged on hours 0 to 12, the floor of the
        connections on 11 h or more, and the second half stops the gateway twelve times, six by a kill."""
        for seed in (731, *range(20)):
            restarts = restart_times(DAY, False)
            plan = schedule(seed, DAY, slots=8, restarts=restarts, disruptions=disruptions(
                seed, DAY, False, 8, restarts, kinds=backend_kinds("beside"), cut_slots=link_slots("beside", 8),
                vm_cut_slots=vm_slots("beside", 8)))
            stops = [fault for fault in plan if fault["kind"] in ("gateway_kill", "gateway_restart")]
            self.assertEqual(sum(fault["kind"] == "gateway_kill" for fault in stops), 6, seed)
            self.assertEqual(len(stops), 12, seed)
            self.assertEqual(stops[0]["at"], 12 * HOUR, seed)
            self.assertLess(stops[-1]["at"] + RECOVERY["gateway_kill"], DAY - 600, seed)
            samples = range(0, DAY, 30)
            lives = lifetimes([{"at": at} for at in samples], [(fault["at"], fault["at"] + 60) for fault in stops])
            long = [life for life in lives if life[-1]["at"] - life[0]["at"] >= FLOOR_MIN_LIFETIME]
            self.assertEqual([life[0]["at"] for life in long], [0], seed)

    def test_global_faults_never_overlap_each_other_or_a_restart(self):
        restarts = [(at - 120, at + 180) for at in restart_times(DAY, False)]
        global_windows = windows([fault for fault in self.plan() if fault["kind"] in GLOBAL])
        for index, window in enumerate(global_windows):
            self.assertFalse(any(overlaps(window, restart) for restart in restarts), window)
            self.assertFalse(any(overlaps(window, other) for other in global_windows[index + 1:]), window)

    def test_slot_faults_never_overlap_a_global_fault_or_each_other_in_one_slot(self):
        plan = self.plan()
        global_windows = windows([fault for fault in plan if fault["kind"] in GLOBAL])
        slot_faults = [fault for fault in plan if fault["kind"] not in GLOBAL]
        for fault in slot_faults:
            self.assertIn(fault["target"], range(8))
            window = windows([fault])[0]
            self.assertFalse(any(overlaps(window, other) for other in global_windows), fault)
            same = [other for other in slot_faults if other is not fault and other["target"] == fault["target"]]
            self.assertFalse(any(overlaps(window, other) for other in windows(same)), fault)

    def test_durations_are_bounded(self):
        for fault in self.plan():
            if fault["kind"] == "db_outage":
                self.assertTrue(60 <= fault["seconds"] <= 180)
            elif fault["kind"] == "link_cut":
                self.assertTrue(5 <= fault["seconds"] <= 60)
            elif fault["kind"] == "disk_full":
                self.assertTrue(60 <= fault["seconds"] <= 120)
            elif fault["kind"] == "engine_stall":
                self.assertTrue(60 <= fault["seconds"] <= 120)
                self.assertTrue(20 <= fault["hold"] <= min(90, fault["seconds"]))
            else:
                self.assertNotIn("seconds", fault)


class Backends(unittest.TestCase):
    def test_a_microvm_run_plans_only_the_kinds_that_mean_the_same_there(self):
        kinds = backend_kinds("firecracker")
        self.assertNotIn("link_cut", kinds)
        self.assertNotIn("disk_full", kinds)
        self.assertEqual(backend_kinds("docker"), KINDS)
        plan = disruptions(731, 8 * HOUR, False, 8, restart_times(8 * HOUR, False), kinds=kinds,
                           vm_cut_slots=vm_slots("firecracker", 8))
        self.assertEqual({fault["kind"] for fault in plan}, set(kinds))

    def test_beside_docker_half_the_slots_run_in_microvms_and_links_are_cut_on_docker_ones_only(self):
        # 18.3.0: microVMs beside Docker in one installation; the disk fault stays with the Docker-only run.
        kinds = backend_kinds("beside")
        self.assertEqual(kinds, tuple(kind for kind in KINDS if kind != "disk_full") + ("vm_link_cut",))
        self.assertEqual([slot_backend("beside", slot) for slot in range(4)],
                         ["docker", "firecracker", "docker", "firecracker"])
        self.assertEqual({slot_backend(backend, 3) for backend in ("docker", "firecracker")}, {"docker", "firecracker"})
        self.assertEqual(link_slots("beside", 8), [0, 2, 4, 6])
        self.assertIsNone(link_slots("docker", 8))
        plan = disruptions(731, DAY, False, 8, restart_times(DAY, False), kinds=kinds,
                           cut_slots=link_slots("beside", 8), vm_cut_slots=vm_slots("beside", 8))
        self.assertEqual({fault["kind"] for fault in plan}, set(kinds))
        cuts = {fault["target"] for fault in plan if fault["kind"] == "link_cut"}
        self.assertTrue(cuts and cuts <= {0, 2, 4, 6}, cuts)
        kills = {fault["target"] for fault in plan if fault["kind"] == "sandbox_kill"}
        self.assertTrue(kills & {1, 3, 5, 7} and kills & {0, 2, 4, 6}, kills)

    def test_the_8_hour_run_restarts_every_2_hours_until_hour_4_then_leaves_one_4_hour_lifetime(self):
        self.assertEqual(restart_times(8 * HOUR, False), [7200, 14400])
        kills = [fault for fault in disruptions(731, 8 * HOUR, False, 8, restart_times(8 * HOUR, False))
                 if fault["kind"] == "gateway_kill"]
        self.assertTrue(kills and all(fault["at"] + RECOVERY["gateway_kill"] < 4 * HOUR for fault in kills))


class WithPauses(unittest.TestCase):
    def test_pauses_keep_clear_of_every_disruption(self):
        restarts = restart_times(DAY, False)
        plan = disruptions(731, DAY, False, 8, restarts)
        faults = schedule(731, DAY, slots=8, restarts=restarts, disruptions=plan)
        global_windows = windows([fault for fault in plan if fault["kind"] in GLOBAL])
        for fault in faults:
            if fault["kind"] != "runtime_link":
                continue
            pause = (fault["at"], fault["at"] + fault["pause_seconds"] + 60)
            self.assertFalse(any(overlaps(pause, window) for window in global_windows), fault)
            same = windows([other for other in plan if other["kind"] not in GLOBAL
                            and other["target"] == fault["target"]])
            self.assertFalse(any(overlaps(pause, window) for window in same), fault)
        kinds = {fault["kind"] for fault in faults}
        self.assertTrue(set(KINDS) <= kinds, "the disruptions are part of the schedule")
        self.assertGreater(sum(fault["kind"] == "runtime_link" for fault in faults), 8 * 6)

    def test_a_pause_never_begins_inside_a_restart_s_recovery(self):
        """A gateway that has just started gives a living sandbox 30 s to link again (ready_seconds), where a running
        one gets two minutes; until that is changed, the plan keeps the two apart (found on 30 Dec 2026)."""
        for seconds, kinds, vm in ((DAY, KINDS, None), (DAY, backend_kinds("beside"), vm_slots("beside", 8))):
            restarts = restart_times(seconds, False)
            for seed in (731, *range(20)):
                plan = disruptions(seed, seconds, False, 8, restarts, kinds=kinds, vm_cut_slots=vm)
                for fault in schedule(seed, seconds, slots=8, restarts=restarts, disruptions=plan):
                    if fault["kind"] == "runtime_link":
                        self.assertFalse(any(at <= fault["at"] < at + RESTART_AFTER for at in restarts),
                                         (seed, fault))

    def test_a_link_and_a_fault_of_the_whole_stack_are_apart_in_both_orders(self):
        """The full plan beside Docker: every link goes 180 s or more after a fault of the whole stack is over, and is
        back 60 s or more before the next one begins."""
        restarts, links = restart_times(DAY, False), ("runtime_link", *SLOT)
        for seed in (731, *range(20)):
            plan = disruptions(seed, DAY, False, 8, restarts, kinds=backend_kinds("beside"),
                               cut_slots=link_slots("beside", 8), vm_cut_slots=vm_slots("beside", 8))
            faults = schedule(seed, DAY, slots=8, restarts=restarts, disruptions=plan)
            whole = [(fault["at"], fault["at"] + fault.get("seconds", 0)) for fault in faults
                     if fault["kind"] in (*GLOBAL, "gateway_restart")]
            for fault in faults:
                if fault["kind"] in links:
                    back = fault["at"] + fault.get("pause_seconds", fault.get("seconds", 0))
                    back += IDLE_SECONDS if fault["kind"] == "vm_link_cut" else 0
                    self.assertTrue(all(fault["at"] >= over + 180 or back + 60 <= begins for begins, over in whole),
                                    (seed, fault))

    def test_without_disruptions_the_plan_is_the_old_one(self):
        self.assertEqual(schedule(731, 7200), schedule(731, 7200, disruptions=[]))


if __name__ == "__main__":
    unittest.main()
