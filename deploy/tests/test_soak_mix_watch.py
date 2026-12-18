"""SOAK-001's watcher lane (ADR-0042; the 18.5.0 hold of 14 Dec 2026): the script the fake model serves the watching task
and its inbox, and the lane that drives one round at a time: a watcher's wakes, a task message with a file and its
answer, the person's Stop watchers, both tasks deleted and settled; beside Docker, rounds alternate Docker and microVMs."""
import unittest
import urllib.error

import soak_mix
import soak_stack
from soak_audit import AuditError
from test_soak_mix import FakeApi


INBOX, WATCHING = "inbox-1", "watching-1"


def turn(kind, **origin):
    return {"event": {"type": "message.user", "origin": dict(kind=kind, **origin)}}


class FakeWatchApi(FakeApi):
    """The stack as the watcher lane sees it: tasks made on a backend, their stored events, watchers and their stop."""

    def __init__(self):
        super().__init__()
        self.made, self.stored_events, self.watchers, self.stops = [], {INBOX: [], WATCHING: []}, [], 0
        self.missing = set()
        # Each task's waiting list of its own (the base fake has one for every task).
        self.queued_by = {INBOX: [], WATCHING: []}

    def create_conversation(self, body, backend):
        if self.failure is not None:
            failure, self.failure = self.failure, None
            raise failure
        identity = INBOX if body["title"] == soak_mix.INBOX_TITLE else WATCHING
        self.made.append((body["title"], backend))
        return {"id": identity, "backend": backend}

    def request(self, path, body=None):
        if path.endswith("/messages/queued"):
            return {"items": list(self.queued_by[path.split("/")[4]])}
        if path.endswith("/watchers/stop"):
            self.stops += 1
            return {}
        if path.endswith("/watchers"):
            return {"watchers": list(self.watchers)}
        return super().request(path, body)

    def delete(self, path):
        identity = path.rsplit("/", 1)[-1].split("?")[0]
        if identity in self.missing:
            raise urllib.error.HTTPError(path, 404, "not_found", {}, None)
        super().delete(path)

    def stored(self, conversation):
        yield list(self.stored_events[conversation])

    def answered(self, wakes=soak_mix.WATCH_WAKES):
        """Both tasks as a good round leaves them before Stop watchers."""
        self.stored_events[WATCHING] = ([turn("watcher", watcher="w1")] * wakes
                                        + [turn("task", task=INBOX, title=soak_mix.INBOX_TITLE, hop=2)])
        self.stored_events[INBOX] = [turn("task", task=WATCHING, title=soak_mix.WATCH_TITLE, hop=1),
                                     {"event": {"type": "tool.result", "content": "the note says: soak note"}}]
        self.watchers = [{"id": "w1", "command": "sh -c ...", "started_at": "2026-12-14T02:00:00Z"}]

    def stopped(self, reason="stopped_by_person"):
        self.stored_events[WATCHING].append({"event": {"type": "watcher.ended", "watcher": "w1", "reason": reason}})
        self.watchers = []


class WatchScenarioTests(unittest.TestCase):
    """The watcher lane's script (ADR-0042; the 18.5.0 hold's gap 2): a watcher, a task message with a file, its answer."""

    def replies(self, phrase):
        mixed = soak_mix.lane_scenario(teams=False, desktops=False, watchers=True)
        return [reply["events"][0] for reply in mixed["responses"] if reply["when"] == phrase]

    def test_the_watching_task_starts_a_watcher_and_sends_the_inbox_a_file(self):
        watch = self.replies(soak_mix.WATCH_PHRASE)
        self.assertEqual([event.get("name") for event in watch[:3]], ["shell", "list_tasks", "send_to_task"])
        self.assertIn("tqa-watch sh -c", watch[0]["arguments"]["command"])
        self.assertIn("sleep {}".format(soak_mix.WATCH_TICK_SECONDS), watch[0]["arguments"]["command"])
        self.assertEqual(watch[1]["arguments"], {"title": soak_mix.INBOX_TITLE})
        self.assertEqual(watch[2]["arguments"]["task_id"], {"task_of": soak_mix.INBOX_TITLE})
        self.assertEqual(watch[2]["arguments"]["attachments"], ["note.txt"])
        self.assertEqual(watch[-1]["type"], "text", "every later wake and the answer end with text")

    def test_the_inbox_waits_then_reads_the_file_and_answers(self):
        inbox = self.replies(soak_mix.INBOX_PHRASE)
        self.assertEqual(inbox[0]["type"], "text", "its first turn only waits")
        self.assertEqual([event.get("name") for event in inbox[1:4]], ["shell", "list_tasks", "send_to_task"])
        self.assertIn("/workspace/uploads/note.txt", inbox[1]["arguments"]["command"])
        self.assertEqual(inbox[3]["arguments"]["task_id"], {"task_of": soak_mix.WATCH_TITLE})
        self.assertEqual(inbox[-1]["type"], "text")

    def test_all_three_lanes_fit_the_models_cap_and_no_phrase_holds_another(self):
        mixed = soak_mix.lane_scenario(teams=True, desktops=True, watchers=True)
        self.assertLessEqual(len(mixed["responses"]), soak_mix.MAX_RESPONSES)
        phrases = {reply["when"] for reply in mixed["responses"]}
        self.assertTrue({soak_mix.WATCH_PHRASE, soak_mix.INBOX_PHRASE} <= phrases)
        for phrase in phrases:
            self.assertFalse(any(phrase in other or other in phrase for other in phrases - {phrase}), phrase)

    def test_the_lane_adds_its_two_sandboxes_within_the_pool(self):
        self.assertEqual(soak_mix.max_live(8, teams=True, desktops=True, watchers=True),
                         soak_stack.max_live(8) + soak_mix.TEAM_SANDBOXES + soak_mix.DESKTOP_SANDBOXES + 2)
        self.assertEqual(soak_mix.max_live(8, teams=False, desktops=False, watchers=True), soak_stack.max_live(8) + 2)
        self.assertTrue(soak_mix.MixOptions(watchers_every=10).on)
        soak_mix.check_mix(soak_mix.MixOptions(watchers_every=10), backend="beside", model="fake")
        with self.assertRaises(AuditError):
            soak_mix.check_mix(soak_mix.MixOptions(watchers_every=1), backend="docker", model="fake")


class WatchLaneTests(unittest.TestCase):
    def lane(self, backends=("docker", "firecracker")):
        api = FakeWatchApi()
        return soak_mix.WatchLane(api, 600, start=0.0, log=lambda *a, **k: None, backends=backends), api

    def drive(self, lane, times):
        for now in times:
            lane.step(now, paused=False, draining=False)

    def test_the_inbox_is_made_and_told_to_wait_before_the_watching_task(self):
        lane, api = self.lane()
        self.drive(lane, [60])
        self.assertEqual(api.made, [(soak_mix.INBOX_TITLE, "docker"), (soak_mix.WATCH_TITLE, "docker")])
        self.assertEqual([path for path, _ in api.messages],
                         ["/api/v1/conversations/inbox-1/messages", "/api/v1/conversations/watching-1/messages"])
        self.assertIn(soak_mix.INBOX_PHRASE, api.messages[0][1]["text"])
        self.assertIn(soak_mix.WATCH_PHRASE, api.messages[1][1]["text"])

    def test_a_round_stops_its_watcher_then_is_judged_deleted_and_settled(self):
        lane, api = self.lane()
        self.drive(lane, [60, 70])
        api.answered(wakes=soak_mix.WATCH_WAKES - 1)
        self.drive(lane, [80])
        self.assertEqual(api.stops, 0, "too few wakes yet: no stop")
        api.answered()
        self.drive(lane, [90, 100])
        self.assertEqual(api.stops, 1, "Stop watchers once, as the person would")
        self.assertEqual(api.deleted, [], "the watcher hasn't ended yet")
        api.stopped()
        self.drive(lane, [110])
        self.assertEqual(api.deleted, ["/api/v1/conversations/inbox-1", "/api/v1/conversations/watching-1"])
        api.probe["sandboxes"] = {INBOX: 1}
        self.drive(lane, [120])
        self.assertFalse(lane.idle(), "the inbox's sandbox is still there: not settled")
        api.probe["sandboxes"] = {}
        self.drive(lane, [130])
        self.assertTrue(lane.idle())
        self.assertEqual({k: lane.records[0][k] for k in ("backend", "wakes", "ended")},
                         {"backend": "docker", "wakes": soak_mix.WATCH_WAKES, "ended": "stopped_by_person"})

    def test_rounds_alternate_docker_and_microvms_beside_docker(self):
        lane, api = self.lane()
        self.drive(lane, [60])
        api.answered()
        self.drive(lane, [70])
        api.stopped()
        self.drive(lane, [80, 90, 660])
        self.assertEqual(api.made[2:], [(soak_mix.INBOX_TITLE, "firecracker"), (soak_mix.WATCH_TITLE, "firecracker")])

    def test_a_wrong_hop_or_another_end_fails_the_run(self):
        lane, api = self.lane()
        self.drive(lane, [60])
        api.answered()
        api.stored_events[INBOX][0]["event"]["origin"]["hop"] = 2
        with self.assertRaisesRegex(AuditError, "inbox's message came from"):
            self.drive(lane, [70])
        lane, api = self.lane()
        self.drive(lane, [60])
        api.answered()
        api.stored_events[WATCHING][-1]["event"]["origin"]["hop"] = 3
        with self.assertRaisesRegex(AuditError, "the answer came from"):
            self.drive(lane, [70])
        lane, api = self.lane()
        self.drive(lane, [60])
        api.answered()
        self.drive(lane, [70])
        api.stopped(reason="exited")
        with self.assertRaisesRegex(AuditError, "the watcher ended"):
            self.drive(lane, [80])

    def test_a_watcher_that_outlives_its_stop_fails_after_the_bound(self):
        lane, api = self.lane()
        self.drive(lane, [60])
        api.answered()
        self.drive(lane, [70, 80])
        with self.assertRaisesRegex(AuditError, "didn't end within .* of Stop watchers"):
            self.drive(lane, [61 + soak_mix.CONVERSATION_SECONDS])

    def test_a_fault_after_the_inbox_is_made_makes_no_second_inbox(self):
        lane, api = self.lane()
        made = api.create_conversation
        faults = [urllib.error.HTTPError("x", 503, "unavailable", {}, None)]

        def watching_task_fails_once(body, backend):
            if body["title"] == soak_mix.WATCH_TITLE and faults:
                raise faults.pop()
            return made(body, backend)
        api.create_conversation = watching_task_fails_once
        self.drive(lane, [60, 65])
        self.assertEqual([title for title, _ in api.made], [soak_mix.INBOX_TITLE, soak_mix.WATCH_TITLE])
        self.assertEqual(len([path for path, _ in api.messages if INBOX in path]), 1, "the inbox told to wait once")
        self.assertEqual(lane.retries, 1)

    @staticmethod
    def dropped(identity, reason, text):
        return {"id": identity, "text": text, "attachments": [], "state": "dropped", "reason": reason,
                "author": {"id": "u1", "email": "soak@example.invalid"}, "created_at": "2026-12-15T02:43:24Z"}

    def test_a_wait_the_inbox_dropped_because_it_could_not_start_is_sent_again_once(self):
        """The 24 h run of 15 Dec 2026 (10:44): an engine stall dropped the inbox's wait message, nothing sent it again,
        and the inbox's first turn became the watching task's message, which names no phrase: the fake model had no
        reply (422) and the inbox's run failed."""
        lane, api = self.lane()
        log = []
        lane.log = lambda kind, **fields: log.append((kind, fields))
        self.drive(lane, [60])
        wait = api.messages[0][1]["text"]
        api.queued_by[INBOX] = [self.dropped("7", "sandbox_failed", wait)]
        self.drive(lane, [65])
        inbox = [body["text"] for path, body in api.messages if INBOX in path]
        self.assertEqual(inbox, [wait, wait])
        self.assertEqual(lane.retries, 1)
        self.assertIn(("mix_retry", {"lane": "watcher", "conversation": INBOX, "error": "sandbox_failed"}), log)
        # Once per dropped record; a new drop is sent again in turn, and the watching task's own drops still are.
        self.drive(lane, [70, 75])
        self.assertEqual(len([path for path, _ in api.messages if INBOX in path]), 2)
        api.queued_by[INBOX].append(self.dropped("8", "runtime_start_failed", wait))
        api.queued_by[WATCHING] = [self.dropped("9", "sandbox_failed", lane.message())]
        self.drive(lane, [80, 85])
        self.assertEqual(len([path for path, _ in api.messages if INBOX in path]), 3)
        self.assertEqual(len([path for path, _ in api.messages if WATCHING in path]), 2)
        self.assertEqual(lane.retries, 3)

    def test_a_wait_a_failed_run_dropped_is_not_sent_again(self):
        lane, api = self.lane()
        self.drive(lane, [60])
        api.queued_by[INBOX] = [self.dropped("7", "run_failed", api.messages[0][1]["text"])]
        self.drive(lane, [65])
        self.assertEqual(len([path for path, _ in api.messages if INBOX in path]), 1)
        self.assertEqual(lane.retries, 0)

    def test_an_inbox_already_deleted_is_gone(self):
        lane, api = self.lane()
        self.drive(lane, [60])
        api.answered()
        self.drive(lane, [70])
        api.stopped()
        api.missing = {INBOX}
        self.drive(lane, [80])
        self.assertEqual(api.deleted, ["/api/v1/conversations/watching-1"])

    def test_on_docker_alone_every_round_is_docker(self):
        api = FakeWatchApi()
        api.backend = "docker"
        mix = soak_mix.MixRun(soak_mix.MixOptions(watchers_every=10), api=api, log=lambda *a, **k: None,
                              clock=lambda: 0.0, sleep=lambda seconds: None)
        mix.start(0.0, {"items": [{"key": "desktop.max_sessions", "value": 2}]})
        self.assertEqual(mix.lanes[0].backends, ("docker",))
        api.backend = "beside"
        mix = soak_mix.MixRun(soak_mix.MixOptions(watchers_every=10), api=api, log=lambda *a, **k: None,
                              clock=lambda: 0.0, sleep=lambda seconds: None)
        mix.start(0.0, {"items": [{"key": "desktop.max_sessions", "value": 2}]})
        self.assertEqual(mix.lanes[0].backends, ("docker", "firecracker"))
        self.assertEqual(mix.finish()["watchers"]["conversations"], 0)


if __name__ == "__main__":
    unittest.main()
