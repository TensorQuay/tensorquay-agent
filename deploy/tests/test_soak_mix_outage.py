"""SOAK-001's mix in a database outage (GW-E-020): a round the outage cut short is set aside on the product's own record
of it, never on the clock alone, its cleanup judged as every round's is (the 24 h run of 15 Dec 2026 ended on a team
opened 0.4 s before an outage of 109 s)."""
import datetime
import unittest
import urllib.error

import soak_mix
from soak_audit import AuditError
from test_soak_mix import FakeApi, ended_team, messages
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


if __name__ == "__main__":
    unittest.main()
