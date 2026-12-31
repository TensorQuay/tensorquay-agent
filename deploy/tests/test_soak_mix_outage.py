"""SOAK-001's mix in a database outage (GW-E-020): a round the outage cut short is set aside on the product's own record
of it, never on the clock alone, its cleanup judged as every round's is (the 24 h run of 15 Dec 2026 ended on a team
opened 0.4 s before an outage of 109 s)."""
import datetime
import unittest
import urllib.error

import soak_mix
from soak_audit import AuditError
from test_soak_mix import FakeApi, ended_team, messages
from test_soak_mix_return import FakeReturnApi
from test_soak_mix_watch import FakeWatchApi

START, END = 1000.0, 1109.0
WINDOW = [START, END]


def stamp(at):
    return datetime.datetime.fromtimestamp(at, datetime.timezone.utc).isoformat().replace("+00:00", "Z")


def event(kind, at=START + 60, run="r-2", **fields):
    return {"type": "event", "run_id": run, "ts": stamp(at), "event": dict(fields, type=kind)}


def failed(at=START + 60, code="provider_error", reason="gateway.store_unavailable 503"):
    return [event("run.started", START - 1), event("run.failed", at, code=code, reason=reason)]


def refused(at=START + 61, content="store_unavailable: the store can't be reached", status="error"):
    return [event("run.started", START - 1), event("tool.result", at, status=status, content=content),
            event("run.completed", at + 1)]


class Api(FakeApi):
    """Each conversation's own events; a read that fails while the database is down."""

    def __init__(self):
        super().__init__()
        self.of, self.down = {}, False

    def stored(self, conversation):
        if self.down:
            raise urllib.error.HTTPError("events", 503, "store_unavailable", {}, None)
        yield list(self.of.get(conversation, self.events))


class OutageTests(unittest.TestCase):
    def lane(self, kind=soak_mix.TeamLane, windows=(WINDOW,)):
        api, log = Api(), []
        lane = kind(api, 600, start=0.0, log=lambda name, **fields: log.append((name, fields)),
                    database_windows=lambda: list(windows))
        return lane, api, log

    def drive(self, lane, times, paused=False, draining=False):
        for now in times:
            lane.step(now, paused=paused, draining=draining)

    LATE = 61 + soak_mix.CONVERSATION_SECONDS

    def test_the_team_of_the_16_december_run_is_set_aside_deleted_and_settled(self):
        lane, api, log = self.lane()
        self.drive(lane, [60, 70])
        api.of["lead-1"] = failed()
        self.drive(lane, [80, self.LATE])
        self.assertEqual(api.deleted, ["/api/v1/conversations/lead-1?with_helpers=true"])
        self.assertFalse(lane.idle(), "its cleanup is still judged")
        self.drive(lane, [self.LATE + 10])
        self.assertTrue(lane.idle())
        self.assertEqual(lane.records, [], "it never counts as a round that ended as asked")
        self.assertEqual([(cut["conversation"], cut["record"]["type"]) for cut in lane.cut], [("lead-1", "run.failed")])
        self.assertIn("mix_cut", [name for name, _ in log])

    def test_the_lane_goes_on_after_it(self):
        lane, api, _ = self.lane()
        self.drive(lane, [60, 70])
        api.of["lead-1"] = failed()
        self.drive(lane, [self.LATE, self.LATE + 10, self.LATE + 20])
        self.assertEqual(len(api.created), 2)

    def test_a_leak_after_it_still_fails_the_run(self):
        lane, api, _ = self.lane()
        self.drive(lane, [60, 70])
        api.of["lead-1"] = failed()
        self.drive(lane, [self.LATE])
        api.probe["counts"]["helper_sandboxes"] = 1
        with self.assertRaisesRegex(AuditError, "helper_sandboxes"):
            self.drive(lane, [self.LATE + soak_mix.SETTLE_SECONDS + 1])

    def test_a_tool_call_the_gateway_refused_in_the_outage_is_its_record_too(self):
        lane, api, _ = self.lane()
        self.drive(lane, [60, 70])
        api.team, api.team_messages = ended_team(helpers=("soak-fixer",)), messages(reports=("soak-fixer",))
        api.of.update({"lead-1": refused(), "helper-r": []})
        self.drive(lane, [80])
        self.assertEqual([cut["record"]["type"] for cut in lane.cut], ["tool.result"])

    def test_a_helper_whose_run_the_outage_failed_is_its_record_too(self):
        lane, api, _ = self.lane()
        self.drive(lane, [60, 70])
        api.team, api.team_messages = ended_team(), messages(reports=("soak-fixer",))
        api.of.update({"lead-1": [], "helper-t": failed(), "helper-r": []})
        self.drive(lane, [80])
        self.assertEqual(len(lane.cut), 1)

    def test_without_the_products_record_the_run_fails(self):
        for why, events in (("nothing recorded", []),
                            ("another failure", failed(reason="provider.refused 400")),
                            ("another code", failed(code="internal")),
                            ("before the outage", failed(at=START - 0.5)),
                            ("after it", failed(at=END + 0.5)),
                            ("a tool's own words", refused(content="cat: store_unavailable: no such file")),
                            ("a tool that worked", refused(content="store_unavailable: x", status="ok"))):
            with self.subTest(why):
                lane, api, _ = self.lane()
                self.drive(lane, [60, 70])
                api.of["lead-1"] = events
                with self.assertRaisesRegex(AuditError, "did not end"):
                    self.drive(lane, [self.LATE])
                self.assertEqual(api.deleted, [])

    def test_without_an_outage_the_run_fails(self):
        lane, api, _ = self.lane(windows=())
        self.drive(lane, [60, 70])
        api.of["lead-1"] = failed()
        with self.assertRaisesRegex(AuditError, "did not end"):
            self.drive(lane, [self.LATE])

    def test_a_run_still_going_is_never_excused(self):
        for last in ([event("run.started", END + 5, run="r-9")], [event("run.started", START + 2, run="r-9")]):
            lane, api, _ = self.lane()
            self.drive(lane, [60, 70])
            api.of["lead-1"] = failed() + last
            with self.assertRaisesRegex(AuditError, "did not end"):
                self.drive(lane, [self.LATE])

    def test_a_team_that_ends_as_asked_counts_though_the_outage_met_it(self):
        lane, api, _ = self.lane()
        self.drive(lane, [60, 70])
        api.team, api.team_messages = ended_team(), messages()
        api.of["lead-1"] = refused()
        self.drive(lane, [80, 90])
        self.assertEqual((len(lane.records), lane.cut), (1, []))

    def test_the_bound_waits_for_the_database_to_be_back(self):
        open_window = [START, float("inf")]
        lane, api, _ = self.lane(windows=(open_window,))
        self.drive(lane, [60, 70])
        api.of["lead-1"] = failed()
        self.drive(lane, [self.LATE], paused=True)
        self.assertEqual((api.deleted, lane.cut), ([], []), "nothing is judged while the database is down")
        api.down = True
        self.drive(lane, [self.LATE + 5])
        api.down, open_window[1] = False, END
        self.drive(lane, [self.LATE + 10])
        self.assertEqual(len(lane.cut), 1)

    def test_a_record_that_can_never_be_read_fails_the_run(self):
        lane, api, _ = self.lane()
        self.drive(lane, [60, 70])
        api.down = True
        with self.assertRaisesRegex(AuditError, "did not end"):
            self.drive(lane, [self.LATE, self.LATE + soak_mix.SETTLE_SECONDS + 1])

    def test_a_desktop_task_the_outage_failed_is_set_aside_and_any_other_failure_is_not(self):
        lane, api, _ = self.lane(soak_mix.DesktopLane)
        self.drive(lane, [60, 70])
        api.of["desk-1"] = failed()
        self.drive(lane, [80])
        self.assertEqual((len(lane.cut), lane.records), (1, []))
        lane, api, _ = self.lane(soak_mix.DesktopLane)
        self.drive(lane, [60, 70])
        api.of["desk-1"] = failed(reason="provider.refused 400")
        with self.assertRaisesRegex(AuditError, "Desktop task desk-1 failed"):
            self.drive(lane, [80])


    def test_a_watcher_round_is_set_aside_on_either_task_s_record(self):
        for cut in ("watching-1", "inbox-1"):
            with self.subTest(cut):
                api = FakeWatchApi()
                lane = soak_mix.WatchLane(api, 600, start=0.0, log=lambda *a, **k: None,
                                          database_windows=lambda: [WINDOW])
                self.drive(lane, [60, 70])
                api.stored_events[cut] = failed()
                self.drive(lane, [80])
                self.assertEqual([round_["record"]["type"] for round_ in lane.cut], ["run.failed"])


class ReportTests(unittest.TestCase):
    def test_every_lane_is_told_of_the_outages(self):
        mix = soak_mix.MixRun(soak_mix.MixOptions(teams_every=10, desktops_every=6, watchers_every=15), Api(),
                              lambda *a, **k: None, database_windows=lambda: [WINDOW])
        mix.start(0.0, {"items": [{"key": "desktop.max_sessions", "value": 2}]})
        self.assertEqual([(lane.kind, lane.database_windows()) for lane in mix.lanes],
                         [("team", [WINDOW]), ("desktop", [WINDOW]), ("watcher", [WINDOW])])

    def test_the_report_names_each_round_set_aside(self):
        api = Api()
        mix = soak_mix.MixRun(soak_mix.MixOptions(teams_every=10), api, lambda *a, **k: None,
                              database_windows=lambda: [WINDOW])
        mix.start(0.0, {"items": [{"key": "desktop.max_sessions", "value": 2}]})
        lane = mix.lanes[0]
        for now in (60, 70):
            lane.step(now, False, False)
        api.of["lead-1"] = failed()
        for now in (OutageTests.LATE, OutageTests.LATE + 10):
            lane.step(now, False, False)
        team = mix.finish()["teams"]
        self.assertEqual((team["conversations"], [cut["conversation"] for cut in team["cut"]]), (0, ["lead-1"]))



def cut(whole, matches, arrives):
    """`whole` as a kill of the gateway leaves it: the first call that `matches` gets no answer; it arrived, or not."""
    left = [True]

    def call(path, body=None):
        if left[0] and matches(path, body):
            left[0] = False
            if arrives:
                whole(path) if body is None else whole(path, body)
            raise urllib.error.URLError("the gateway was killed")
        return whole(path) if body is None else whole(path, body)
    return call


class LostAnswerTests(unittest.TestCase):
    """A gateway kill takes a call's answer, not always the call (1 Jan 2027: laid over the lanes' own times, the 24 h
    plan kills the gateway in the middle of a watcher's round, which no run had met). A round goes on from what is stored."""

    def judged(self, kind):
        """A lane whose round is over but for its delete, on a stand-in that says 404 for a task it has deleted."""
        log = lambda *a, **k: None  # noqa: E731
        if kind == "watcher":
            api = FakeWatchApi()
            lane = soak_mix.WatchLane(api, 600, start=0.0, log=log)
            lane.step(60, paused=False, draining=False)
            api.answered()
            lane.step(70, paused=False, draining=False)
            api.stopped()
        elif kind == "return":
            api = FakeReturnApi()
            lane = soak_mix.ReturnLane(api, 600, start=0.0, log=log)
            for now in range(60, 600, 5):
                if len(api.messages) == 4:
                    break
                lane.step(now, paused=False, draining=False)
        else:
            api = FakeApi()
            lane = (soak_mix.TeamLane if kind == "team" else soak_mix.DesktopLane)(api, 600, start=0.0, log=log)
            lane.step(60, paused=False, draining=False)
            lane.step(65, paused=False, draining=False)
            api.team, api.team_messages = ended_team(), messages()
            api.events = [{"event": {"type": "run.completed"}}]
            api.probe["screens"] = {lane.conversation: 1}
        gone, delete, request, stored = set(), api.delete, api.request, api.stored

        def known(path):
            task = path.split("/")[4].split("?")[0]
            if task in gone:
                raise urllib.error.HTTPError(path, 404, "not_found", {}, None)
            return task

        def deletes(path):
            task = known(path)
            delete(path)
            gone.add(task)

        def asks(path, body=None):
            known(path)
            return request(path, body)

        def reads(conversation):
            known("/api/v1/conversations/" + conversation)
            return stored(conversation)
        api.delete, api.request, api.stored = deletes, asks, reads
        return lane, api, gone

    def test_a_delete_without_an_answer_is_asked_again_and_nothing_else_is(self):
        for kind in ("team", "desktop", "watcher", "return"):
            for arrives in (True, False):
                for nth in (0, 1) if kind == "watcher" else (0,):
                    with self.subTest(kind=kind, arrives=arrives, nth=nth):
                        lane, api, gone = self.judged(kind)
                        task = [lane.conversation] if kind != "watcher" else [lane.inbox, lane.conversation]
                        api.delete = cut(api.delete, lambda path, _, own=task[nth]: own in path, arrives)
                        lane.step(700, paused=False, draining=False)
                        self.assertEqual((lane.state, lane.records), ("running", []), "no answer: not settling yet")
                        lane.step(705, paused=False, draining=False)
                        self.assertEqual(gone, set(task))
                        api.probe["screens"] = {}
                        lane.step(710, paused=False, draining=False)
                        self.assertEqual((lane.state, len(lane.records), lane.retries), ("waiting", 1, 1))

    def test_a_task_that_is_gone_before_its_first_delete_fails_the_run(self):
        for kind in ("team", "desktop", "watcher", "return"):
            with self.subTest(kind=kind):
                lane, api, _ = self.judged(kind)

                def gone(path):
                    raise urllib.error.HTTPError(path, 404, "not_found", {}, None)
                api.delete = gone
                with self.assertRaises(urllib.error.HTTPError):
                    lane.step(700, paused=False, draining=False)

    def test_a_delete_that_never_gets_an_answer_fails_after_the_bound(self):
        lane, api, _ = self.judged("desktop")

        def away(path):
            raise urllib.error.URLError("away")
        api.delete = away
        bound = 60 + soak_mix.CONVERSATION_SECONDS + soak_mix.SETTLE_SECONDS
        for now in range(700, bound, 5):
            lane.step(now, paused=False, draining=False)
        with self.assertRaises(AuditError):
            lane.step(bound, paused=False, draining=False)

    def stopping(self, arrives):
        api = FakeWatchApi()
        lane = soak_mix.WatchLane(api, 600, start=0.0, log=lambda *a, **k: None)
        lane.step(60, paused=False, draining=False)
        api.answered()
        api.request = cut(api.request, lambda path, _: path.endswith("/watchers/stop"), arrives)
        lane.step(70, paused=False, draining=False)
        self.assertEqual((api.stops, lane.stopped), (int(arrives), False))
        return lane, api

    def test_stop_watchers_without_an_answer_is_pressed_again_only_while_a_watcher_is_listed(self):
        for arrives in (True, False):
            with self.subTest(arrives=arrives):
                lane, api = self.stopping(arrives)
                if arrives:
                    api.watchers = []  # off the list at once; its end comes into the history later
                lane.step(75, paused=False, draining=False)
                self.assertEqual((api.stops, lane.stopped), (1, True))
                api.stopped()
                lane.step(80, paused=False, draining=False)
                self.assertEqual((lane.state, lane.record["ended"]), ("settling", "stopped_by_person"))

    def test_stop_watchers_refused_while_the_runtime_is_not_linked_again_is_pressed_again(self):
        """The gateway is ready 2 s after its kill, the task's runtime links again later: 409 sandbox_not_ready until then."""
        for code in (409, 403):
            with self.subTest(code=code):
                api = FakeWatchApi()
                lane = soak_mix.WatchLane(api, 600, start=0.0, log=lambda *a, **k: None)
                lane.step(60, paused=False, draining=False)
                api.answered()
                whole, refusals = api.request, [code, code]

                def request(path, body=None, whole=whole, refusals=refusals):
                    if path.endswith("/watchers/stop") and refusals:
                        raise urllib.error.HTTPError(path, refusals.pop(), "refused", {}, None)
                    return whole(path, body)
                api.request = request
                if code != 409:
                    with self.assertRaises(urllib.error.HTTPError):
                        lane.step(70, paused=False, draining=False)
                    continue
                for now, stops in ((70, 0), (75, 0), (80, 1), (85, 1)):
                    lane.step(now, paused=False, draining=False)
                    self.assertEqual(api.stops, stops)
                api.stopped()
                lane.step(90, paused=False, draining=False)
                self.assertEqual((lane.state, lane.retries), ("settling", 2))

    def test_a_watcher_that_ended_otherwise_still_fails_the_run(self):
        lane, api = self.stopping(arrives=False)
        api.stopped(reason="exited")  # it died in the kill: nobody's press ended it
        lane.step(75, paused=False, draining=False)
        with self.assertRaisesRegex(AuditError, "the watcher ended"):
            lane.step(80, paused=False, draining=False)

    def test_a_dropped_message_goes_again_until_that_arrives_and_never_twice(self):
        for arrived in ("not", "in the list", "in the history"):
            with self.subTest(arrived=arrived):
                api = FakeApi()
                lane = soak_mix.DesktopLane(api, 600, start=0.0, log=lambda *a, **k: None)
                lane.step(60, paused=False, draining=False)
                self.assertEqual(len(api.messages), 1)
                api.queued = [{"id": "7", "state": "dropped", "reason": "sandbox_failed", "text": lane.message()}]
                api.request = cut(api.request, lambda path, body: body is not None and path.endswith("/messages"),
                                  arrived != "not")
                lane.step(65, paused=False, draining=False)
                if arrived == "in the list":
                    api.queued.append({"id": "8", "state": "sent", "taken": False, "text": lane.message()})
                elif arrived == "in the history":  # a run has taken it, and the list leaves it out
                    api.events = [{"event": {"type": "message.user", "text": lane.message()}}]
                for now in (70, 75, 80):
                    lane.step(now, paused=False, draining=False)
                self.assertEqual(len(api.messages), 2, "the first one, and once more")

    def test_a_return_round_never_sends_its_next_words_for_a_message_that_arrived(self):
        """Its answer lost, the message is in the history: the lane's next words aren't due before it has
        read the files that the answer shows."""
        for arrives in (True, False):
            with self.subTest(arrives=arrives):
                api = FakeReturnApi()
                lane = soak_mix.ReturnLane(api, 600, start=0.0, log=lambda *a, **k: None)
                whole, sends = api.request, []

                def request(path, body=None, api=api, whole=whole, sends=sends, arrives=arrives):
                    if "/files/content" in path and "files" not in sends:
                        sends.append("files")
                    if body is None or not path.endswith("/messages"):
                        return whole(path, body)
                    sends.append(body["text"])
                    if len(sends) == 1:  # the start fails
                        api.queued = [{"id": "7", "state": "dropped", "reason": "sandbox_failed", "text": body["text"]}]
                        return {}
                    if len(sends) == 2:  # sent again: the answer is lost, the message arrives or not
                        if arrives:
                            whole(path, body)
                        raise urllib.error.URLError("the gateway was killed")
                    return whole(path, body)
                api.request = request
                for now in range(60, 640, 5):
                    lane.step(now, paused=False, draining=False)
                words = ["SOAK-RETURN 0: write a report with a picture.", "This turn is left out.",
                         "Go on from the report.", "Is it all there again?"]
                self.assertEqual(sends, [words[0]] * (2 if arrives else 3) + ["files"] + words[1:])
                self.assertEqual([record["proved"] for record in lane.records], [True])


if __name__ == "__main__":
    unittest.main()
