"""The people suite's driver (demo_people.py), with Docker mocked: its scenario, its channels and how the two writers'
times are judged."""

import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch
import uuid

import demo_people as people

SPACE = "00000000-0000-0000-0000-000000000002"


class PeopleTests(unittest.TestCase):
    def test_every_story_s_phrase_is_in_the_scenario_and_in_the_spec(self):
        scenario = json.loads((people.FIXTURES / "people.json").read_text())
        self.assertEqual(scenario["select"], "prompt")
        spec = (Path(__file__).resolve().parents[2] / "web" / "e2e" / "people-stack.spec.ts").read_text()
        for phrase in {reply["when"] for reply in scenario["responses"]}:
            self.assertIn(phrase, spec)

    def ask(self, *asked):
        """What each request ends in, and the scenario left behind."""
        env = {}
        people.configure(None, env)
        scenario = Path(env["TQA_PEOPLE_SCENARIO"])
        self.assertEqual(scenario.stat().st_mode & 0o777, 0o644)
        with tempfile.TemporaryDirectory() as temporary, patch.object(people.compose, "command") as command:
            channels = people.Channels(Path(temporary) / "markers", ["compose"], env).start()
            for one in asked:
                (channels.markers / people.READY).unlink(missing_ok=True)
                partial = channels.markers / "asked"
                partial.write_text(json.dumps(one))
                partial.rename(channels.markers / people.WANTED)
                limit = time.monotonic() + 10
                ends = [channels.markers / name for name in (people.READY, people.FAILED)]
                while not any(end.exists() for end in ends) and time.monotonic() < limit:
                    time.sleep(0.02)
            channels.finish()
            return channels, scenario.read_text(), [call.args[0] for call in command.call_args_list]

    def test_a_channel_s_id_goes_into_the_scenario_and_the_model_starts_again(self):
        identity = str(uuid.uuid4())
        channels, text, commands = self.ask({"name": "answers", "id": identity})
        self.assertEqual((channels.outcome, channels.named), (None, ["answers"]))
        self.assertEqual(text.count(identity), 2)
        self.assertNotIn("CHANNEL_OF_answers", text)
        self.assertIn("CHANNEL_OF_files", text)
        self.assertEqual(commands[0], ["compose", "restart", "fake-model"])

    def test_an_unknown_channel_one_named_twice_and_no_id_are_refused(self):
        good = {"name": "files", "id": str(uuid.uuid4())}
        for asked in ([{"name": "other", "id": good["id"]}], [good, good], [{"name": "files", "id": "x"}]):
            channels, _, _ = self.ask(*asked)
            self.assertIn("a channel could not be named", channels.outcome)

    def beats(self, run, watcher, left=130.0):
        with tempfile.TemporaryDirectory() as temporary:
            folder = Path(temporary) / "workspaces" / SPACE
            folder.mkdir(parents=True)
            for name, times in (("run", run), ("watcher", watcher)):
                (folder / (name + "-beats.txt")).write_text("".join("{}\n".format(at) for at in times))
            people.verify_beats(Path(temporary), "share", {"workspace": SPACE, "cut": 100.4, "left": left})

    def test_a_writer_that_goes_on_is_found(self):
        stopped, on = list(range(90, 104)), list(range(90, 125))
        self.beats(stopped, stopped)
        with self.assertRaisesRegex(AssertionError, "the run still wrote"):
            self.beats(on, stopped)
        with self.assertRaisesRegex(AssertionError, "the watcher still wrote"):
            self.beats(stopped, on)

    def test_a_writer_that_had_ended_before_or_a_look_too_short_proves_nothing(self):
        stopped = list(range(90, 104))
        with self.assertRaisesRegex(AssertionError, "the watcher was not writing"):
            self.beats(stopped, [80, 81])
        with self.assertRaisesRegex(AssertionError, "left too early"):
            self.beats(stopped, stopped, left=108.0)


if __name__ == "__main__":
    unittest.main()
