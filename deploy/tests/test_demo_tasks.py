"""The tasks suite's driver (demo_tasks.py), with Docker mocked: its scenario, its second model, and what it does and
finds on the spec's request."""

import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

import demo_tasks as tasks

LOCAL = ("[[routes]]\nname='local'\nprotocol='openai_chat'\nbase_url='http://fake-model:8080/v1'\nmodel='fixture'\n"
         "auth={kind='bearer'}\nkey_ref='secrets/local'\n")
TASK = "00000000-0000-0000-0000-000000000001"


class TasksTests(unittest.TestCase):
    def test_every_story_s_phrase_is_in_the_scenario_and_in_the_spec(self):
        scenario = json.loads((tasks.FIXTURES / "tasks.json").read_text())
        self.assertEqual(scenario["select"], "prompt")
        self.assertEqual(list(scenario["by_model"]), [tasks.SECOND_ROUTE])
        spec = (Path(__file__).resolve().parents[2] / "web/e2e/tasks-stack.spec.ts").read_text()
        for phrase in {reply["when"] for reply in scenario["responses"]}:
            self.assertIn(phrase, spec)

    def test_the_suite_runs_its_own_stories(self):
        """A suite the browser's configuration doesn't name runs the basic story instead, and ends green."""
        config = (Path(__file__).resolve().parents[2] / "web/playwright.stack.config.ts").read_text()
        self.assertIn('tasks: "tasks-stack.spec.ts"', config)

    def test_the_second_model_is_a_route_of_its_own(self):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / "models.toml").write_text(LOCAL)
            with patch.object(tasks.compose, "ownership"):
                tasks.configure(directory, {"TQA_DESKTOP_TEST_IMAGE": "sha256:1"})
                models = (directory / "models.toml").read_text()
                self.assertTrue(models.startswith(LOCAL))
                second = models[len(LOCAL):]
                self.assertIn("name='second'\ndisplay_name='Second model'", second)
                self.assertIn("model='second'", second)
                with self.assertRaisesRegex(ValueError, "TQA_DESKTOP_TEST_IMAGE"):
                    tasks.configure(directory, {"TQA_STACK_BACKEND": "docker"})

    def asked(self, request, outputs=()):
        """What one request ends in, with `outputs` as what Docker prints for its commands, in order."""
        env = {"TQA_SANDBOX_NETWORK": "net", "TQA_STORAGE_ROOT": "/s"}
        with tempfile.TemporaryDirectory() as temporary:
            printed = [Mock(stdout=text) for text in outputs]
            with patch.object(tasks.compose, "command", side_effect=printed) as command:
                hands = tasks.Hands(Path(temporary) / "markers", ["compose"], env).start()
                (hands.markers / "ask").write_text(json.dumps(request))
                limit = time.monotonic() + 10
                while not (hands.markers / "answer").exists() and time.monotonic() < limit:
                    time.sleep(0.02)
                hands.finish()
                return hands, json.loads((hands.markers / "answer").read_text()), [
                    call.args[0] for call in command.call_args_list]

    def test_a_restart_stops_all_three_before_it_starts_any(self):
        hands, answer, commands = self.asked({"do": "restart"}, ["", ""])
        self.assertEqual((answer, hands.restarts, hands.failed), ({"ok": 1}, 1, None))
        self.assertEqual(commands[0], ["compose", "stop", "gateway", "web", "postgres"])
        self.assertEqual(commands[1][:3], ["compose", "up", "-d"])

    def test_a_look_names_what_bears_the_id(self):
        found = "/storage/workspaces/{0}.ext4\n/storage/runtime-state/{0}\n".format(TASK)
        _, answer, _ = self.asked({"do": "look", "id": TASK}, [found, "abc\n"])
        self.assertEqual(answer, {"ok": {"paths": ["runtime-state/" + TASK, "workspaces/" + TASK + ".ext4"],
                                         "containers": 1}})

    def test_a_trace_in_an_unknown_place_and_a_strange_id_are_failures(self):
        hands, answer, _ = self.asked({"do": "look", "id": TASK}, ["/storage/new-place/" + TASK, ""])
        self.assertIn("doesn't know", answer["failed"])
        self.assertIsNotNone(hands.failed)
        _, answer, commands = self.asked({"do": "look", "id": "*"})
        self.assertIn("not an id", answer["failed"])
        self.assertEqual(commands, [])


if __name__ == "__main__":
    unittest.main()
