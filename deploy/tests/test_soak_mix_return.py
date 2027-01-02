"""SOAK-001's return lane (ADR-0048; 18.7.0): the script the fake model serves, and the lane that drives one task a round:
an answer that shows files, going back, going on, and bringing back, on a stand-in that numbers its answers as the model
does."""
import base64
import unittest
import urllib.error

import soak_mix
import soak_stack
from soak_audit import AuditError
from test_soak_mix import FakeApi

TASK = "returning-1"


class FakeReturnApi(FakeApi):
    """The stack as the return lane sees it. Every message is answered at once, by the script and the number of answers
    that the model gets: `forgets` False is a gateway that sends it what was left out all the same, `returns` False one
    that never brings a part back to it."""

    def __init__(self):
        super().__init__()
        self.made, self.journal, self.parts, self.changes = [], [], [], []
        self.forgets, self.returns, self.hidden = True, True, []
        self.asks, self.refuse, self.picture = 1, [], {"binary": True, "size": 70, "text": None}
        self.script = [reply["events"][0] for reply in soak_mix.return_replies()]

    def create_conversation(self, body, backend):
        self.made.append((body["title"], backend))
        return {"id": TASK, "backend": backend}

    def add(self, run, **event):
        self.journal.append({"seq": len(self.journal) + 1, "run_id": run, "event": event})

    def earlier(self):
        """How many answers the model gets."""
        parts = (self.parts if self.forgets else []) + ([] if self.returns else self.hidden)
        return sum(1 for item in self.journal if item["event"]["type"] == "model.completed"
                   and not any(part["from"] <= item["seq"] <= part["to"] for part in parts))

    def answer(self, text):
        self.add(None, type="message.user", text=text)
        run = "r-{}".format(len(self.journal))
        self.add(run, type="run.started")
        for _ in range(self.asks - 1):
            self.add(run, type="model.completed")
        while True:
            said = self.script[self.earlier()]
            if said["type"] == "text":
                self.add(run, type="text.delta", text=said["text"][:4])
                self.add(run, type="text.delta", text=said["text"][4:])
            self.add(run, type="model.completed")
            if said["type"] == "text":
                break
        self.add(run, type="run.completed")

    def refused(self, path):
        if self.refuse:
            raise urllib.error.HTTPError(path, self.refuse.pop(0), "refused", {}, None)

    def seen(self, body):
        assert body["last_seq"] == len(self.journal) and body["left_out"] == self.parts, body

    def put(self, path, body):
        self.refused(path)
        self.seen(body)
        self.changes.append("back to {}".format(body["from"]))
        self.parts = [{"from": body["from"], "to": len(self.journal)}]
        self.hidden = list(self.parts)
        return {"left_out": self.parts}

    def request(self, path, body=None):
        if path.endswith("/bring-back"):
            self.refused(path)
            self.seen(body)
            self.changes.append("brought back")
            self.parts = []
            return {"left_out": []}
        if path.endswith("/messages"):
            super().request(path, body)
            self.answer(body["text"])
            return {}
        if "/files/content?path=" in path:
            return (self.picture if path.endswith(soak_mix.PICTURE)
                    else {"binary": False, "size": 11, "text": "soak report"})
        if path.endswith("/" + TASK):
            return {"id": TASK, "left_out": list(self.parts)}
        return super().request(path, body)

    def stored(self, conversation):
        yield list(self.journal)


class ReturnScriptTests(unittest.TestCase):
    def test_the_first_answer_shows_two_files_that_its_command_wrote(self):
        command, answer, *_ = [reply["events"][0] for reply in soak_mix.return_replies()]
        for name in (soak_mix.REPORT, soak_mix.PICTURE):
            self.assertIn("> " + name, command["arguments"]["command"])
            self.assertIn("]({})".format(name), answer["text"])
        self.assertTrue(base64.b64decode(soak_mix.PICTURE_BASE64).startswith(b"\x89PNG"))

    def test_each_later_answer_says_how_many_came_before_it(self):
        texts = [reply["events"][0].get("text") for reply in soak_mix.return_replies()]
        self.assertEqual(texts[2:], ["Answer {}.".format(number) for number in range(2, len(texts))])

    def test_all_four_lanes_fit_the_models_cap_and_no_phrase_holds_another(self):
        mixed = soak_mix.lane_scenario(teams=True, desktops=True, watchers=True, returns=True)
        self.assertLessEqual(len(mixed["responses"]), soak_mix.MAX_RESPONSES)
        phrases = {reply["when"] for reply in mixed["responses"]}
        self.assertIn(soak_mix.RETURN_PHRASE, phrases)
        for phrase in phrases:
            self.assertFalse(any(phrase in other or other in phrase for other in phrases - {phrase}), phrase)

    def test_the_lane_is_off_unless_asked_and_adds_one_sandbox_within_the_pool(self):
        self.assertFalse(soak_mix.MixOptions().on)
        options = soak_mix.MixOptions(returns_every=10)
        self.assertTrue(options.on)
        soak_mix.check_mix(options, backend="beside", model="fake")
        with self.assertRaises(AuditError):
            soak_mix.check_mix(soak_mix.MixOptions(returns_every=61), backend="beside", model="fake")
        self.assertEqual(soak_mix.max_live(8, True, True, True, True), soak_mix.max_live(8, True, True, True) + 1)
        self.assertEqual(soak_mix.max_live(8, False, False, returns=True), soak_stack.max_live(8) + 1)


class ReturnLaneTests(unittest.TestCase):
    def lane(self):
        api, log = FakeReturnApi(), []
        return soak_mix.ReturnLane(api, 600, start=0.0, log=lambda kind, **what: log.append((kind, what)),
                                   backends=("docker", "firecracker")), api, log

    def drive(self, lane, until=400):
        for now in range(60, until, 5):
            lane.step(now, paused=False, draining=False)

    def test_a_round_shows_files_goes_back_goes_on_and_brings_back(self):
        lane, api, _ = self.lane()
        self.drive(lane)
        self.assertEqual([body["text"] for _, body in api.messages], [
            "SOAK-RETURN 0: write a report with a picture.", "This turn is left out.", "Go on from the report.",
            "Is it all there again?"])
        self.assertEqual(len(api.changes), 2)
        self.assertEqual(api.changes[1], "brought back")
        self.assertEqual([record["proved"] for record in lane.records], [True])
        self.assertEqual(api.deleted, ["/api/v1/conversations/" + TASK])
        self.assertTrue(lane.idle())

    def test_the_rounds_alternate_docker_and_microvms(self):
        lane, api, _ = self.lane()
        self.drive(lane)
        api.journal, api.parts = [], []
        for now in range(660, 1000, 5):
            lane.step(now, paused=False, draining=False)
        self.assertEqual([backend for _, backend in api.made], ["docker", "firecracker"])
        self.assertEqual([record["backend"] for record in lane.records], ["docker", "firecracker"])

    def test_what_was_left_out_and_still_reaches_the_model_fails(self):
        lane, api, _ = self.lane()
        api.forgets = False
        with self.assertRaisesRegex(AuditError, "what was left out still reached the model: answer 3 after 2"):
            self.drive(lane)

    def test_what_was_brought_back_and_never_reaches_the_model_fails(self):
        lane, api, _ = self.lane()
        api.returns = False
        with self.assertRaisesRegex(AuditError, "what was brought back didn't reach the model: answer 3 after 2"):
            self.drive(lane)

    def test_a_picture_that_cannot_be_read_fails(self):
        lane, api, _ = self.lane()
        api.picture = {"binary": True, "size": 0, "text": None}
        with self.assertRaisesRegex(AuditError, "the picture reads"):
            self.drive(lane)

    def test_a_refusal_for_now_is_asked_again_and_another_one_fails(self):
        lane, api, log = self.lane()
        api.refuse = [409, 409]
        self.drive(lane)
        self.assertEqual([record["proved"] for record in lane.records], [True])
        self.assertEqual(lane.retries, 2)
        self.assertEqual([what["error"] for kind, what in log if kind == "mix_retry"], ["refused for now"] * 2)
        lane, api, _ = self.lane()
        api.refuse = [422]
        with self.assertRaises(urllib.error.HTTPError):
            self.drive(lane)

    def test_a_round_in_which_the_model_was_asked_twice_proves_nothing_and_says_so(self):
        lane, api, _ = self.lane()
        api.asks = 2
        self.drive(lane)
        self.assertEqual([record["proved"] for record in lane.records], [False])

    def test_a_run_whose_rounds_mostly_prove_nothing_fails_at_its_end(self):
        for proved, good in (([True, False], True), ([True, False, False], False), ([], True)):
            lane, api, log = self.lane()
            lane.records = [{"proved": each} for each in proved]
            mix = soak_mix.MixRun(soak_mix.MixOptions(returns_every=10), api, lambda *a, **k: None)
            mix.lanes = [lane]
            with self.subTest(proved=proved):
                if good:
                    self.assertEqual(mix.finish()["returns"]["conversations"], len(proved))
                else:
                    with self.assertRaisesRegex(AuditError, "only 1 of 3 return rounds proved"):
                        mix.finish()

    def test_a_failed_run_fails_the_round(self):
        lane, api, _ = self.lane()
        lane.step(60, paused=False, draining=False)
        api.add("r-1", type="run.failed")
        with self.assertRaisesRegex(AuditError, "a run failed"):
            self.drive(lane)

    def test_the_message_that_was_dropped_is_the_one_sent_again(self):
        lane, api, _ = self.lane()
        lane.step(60, paused=False, draining=False)
        api.answer(lane.words()[0])
        lane.sent = True
        api.queued = [{"id": "m-1", "state": "dropped", "reason": "sandbox_failed"}]
        self.assertTrue(lane.resend_dropped())
        self.assertEqual(api.messages[-1][1]["text"], lane.words()[1])

    def test_a_round_ends_by_itself_whichever_message_a_failed_start_dropped(self):
        """The 24 h run of 1 Jan 2027 ended at 15 h 47 min: an engine stall dropped the round's first message, the lane
        sent it again and it was answered, but its record stays listed, and the lane waited for an empty list."""
        for dropped in range(4):
            with self.subTest(dropped=dropped):
                lane, api, _ = self.lane()
                whole = api.request

                def request(path, body=None, api=api, whole=whole, left=[dropped]):
                    if body is not None and path.endswith("/messages"):
                        left[0] -= 1
                        if left[0] == -1:
                            api.messages.append((path, body))
                            api.queued.append({"id": "m-1", "state": "dropped", "reason": "sandbox_failed"})
                            return {}
                    return whole(path, body)
                api.request = request
                words = lane.words()
                self.drive(lane, until=640)
                self.assertEqual([body["text"] for _, body in api.messages],
                                 words[:dropped + 1] + words[dropped:])
                self.assertEqual([record["proved"] for record in lane.records], [True])

    def test_only_a_message_that_still_waits_holds_the_next_one_back(self):
        """What the list keeps for the retention holds nothing back: a drop sent again, a message a run has taken."""
        for item, waits in (({"state": "held"}, True), ({"state": "waiting_for_slot"}, True),
                            ({"state": "sent", "taken": False}, True), ({"state": "sent"}, False),
                            ({"state": "dropped", "reason": "sandbox_failed"}, True),
                            ({"state": "dropped", "reason": "sandbox_failed", "again": True}, False)):
            with self.subTest(item=item):
                lane, api, _ = self.lane()
                lane.conversation, api.queued = TASK, [{"id": "m-1", **item}]
                if item.get("again"):
                    lane.resent.add("m-1")
                lane.say("Next.")
                self.assertEqual(len(api.messages), 0 if waits else 1)

    def test_a_round_held_back_to_its_end_names_what_held_it(self):
        """A drop that is never sent again (its reason is no failed start's) holds the round: the error says so."""
        lane, api, _ = self.lane()
        lane.step(60, paused=False, draining=False)
        lane.step(65, paused=False, draining=False)
        api.queued = [{"id": "m-1", "state": "dropped", "reason": "sandbox_lost"}]
        with self.assertRaisesRegex(AuditError, r"within 900 s; held back by m-1 \(dropped, sandbox_lost\)"):
            self.drive(lane, until=1000)

    def test_a_round_that_nothing_held_back_says_no_more_than_its_time(self):
        lane, api, _ = self.lane()
        lane.step(60, paused=False, draining=False)
        api.queued = [{"id": "m-1", "state": "held"}]
        lane.say("Next.")
        api.queued = []
        lane.say("Next.")
        self.assertTrue(lane.overdue().endswith("did not end within 900 s"))


if __name__ == "__main__":
    unittest.main()
