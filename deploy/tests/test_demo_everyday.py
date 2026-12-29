"""The everyday suite's driver (demo_everyday.py), with Docker mocked: its scenario, its settings, its five stops and how
the gateway's record is judged."""

import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import Mock, patch

import demo_everyday as everyday

LOCAL = ("[[routes]]\nname='local'\nprotocol='openai_chat'\nbase_url='http://fake-model:8080/v1'\nmodel='fixture'\n"
         "auth={kind='bearer'}\nkey_ref='secrets/local'\n")
TASK = "00000000-0000-0000-0000-000000000001"


class EverydayTests(unittest.TestCase):
    def test_every_story_s_phrase_is_in_the_scenario_and_in_a_spec(self):
        scenario = json.loads((everyday.FIXTURES / "everyday.json").read_text())
        self.assertEqual(scenario["select"], "prompt")
        specs = "".join((Path(__file__).resolve().parents[2] / "web" / "e2e" / name).read_text()
                        for name in ("everyday-stack.spec.ts", "everyday-trouble-stack.spec.ts"))
        for phrase in {reply["when"] for reply in scenario["responses"]}:
            self.assertIn(phrase, specs)

    def settings(self, gateway):
        with tempfile.TemporaryDirectory() as temporary:
            directory = Path(temporary)
            (directory / "gateway.toml").write_text(gateway)
            (directory / "models.toml").write_text(LOCAL)
            with patch.object(everyday.compose, "ownership"):
                everyday.configure(directory, {})
            return (directory / "gateway.toml").read_text(), (directory / "models.toml").read_text()

    def test_the_quota_is_small_in_docker_and_in_a_microvm(self):
        for gateway in ("[tasks]\nauto_title=false\n", "[tasks]\n[workspaces]\nquota_bytes=999\n[[templates]]\n"):
            text, _ = self.settings(gateway)
            self.assertEqual(text.count("[workspaces]"), 1)
            self.assertIn("quota_bytes=67108864\ncheck_seconds=5\n", text)
            self.assertNotIn("999", text)

    def test_the_route_that_is_down_falls_back_to_the_one_that_works(self):
        _, models = self.settings("[tasks]\n")
        self.assertTrue(models.startswith(LOCAL))
        down = models[len(LOCAL):]
        self.assertIn("name='first'", down)
        self.assertIn("http://fake-model:9/v1", down)
        self.assertIn("fallbacks=['local']", down)

    def ended(self, *listed, wanted=TASK):
        """What one request ends in, with `listed` as the containers Docker lists for the task, look by look; the last
        stays."""
        looks = [Mock(stdout="\n".join(running)) for running in listed]

        def answer(args, *_, **__):
            return looks.pop(0) if args[1] == "ps" and len(looks) > 1 else looks[0]

        with tempfile.TemporaryDirectory() as temporary:
            with patch.object(everyday.compose, "command", side_effect=answer) as command:
                stops = everyday.FiveStops(Path(temporary) / "markers", {"TQA_SANDBOX_NETWORK": "net"}).start()
                (stops.markers / everyday.WANTED).write_text(wanted)
                limit = time.monotonic() + 10
                names = (everyday.KILLED, everyday.FAILED)
                while not any((stops.markers / name).exists() for name in names) and time.monotonic() < limit:
                    time.sleep(0.02)
                stops.finish()
            return stops, [call.args[0] for call in command.call_args_list]

    def test_a_stop_ends_the_task_s_one_environment(self):
        stops, commands = self.ended(["abc"])
        self.assertEqual((stops.kills, stops.outcome), (1, None))
        self.assertIn(["docker", "kill", "abc"], commands)

    def test_a_stop_with_none_or_two_environments_fails_and_ends_nothing(self):
        for running in ([], ["abc", "def"]):
            stops, commands = self.ended(running)
            self.assertEqual(stops.kills, 0)
            self.assertIn("expected one running environment", stops.outcome)
            self.assertFalse([command for command in commands if "kill" in command])

    def test_a_stop_ends_the_replacement_too_where_the_spec_asks_for_it(self):
        # The next look still finds the first, or none, until the replacement runs.
        stops, commands = self.ended(["abc"], ["abc"], [], ["def"], wanted=TASK + " replacement")
        self.assertEqual((stops.kills, stops.quick, stops.outcome), (1, 1, None))
        self.assertEqual([command[2] for command in commands if command[1] == "kill"], ["abc", "def"])

    def test_a_replacement_that_never_comes_fails(self):
        with patch.object(everyday.FiveStops, "replacement_seconds", 0.05):
            stops, commands = self.ended(["abc"], [], wanted=TASK + " replacement")
        self.assertEqual((stops.kills, stops.quick), (0, 0))
        self.assertIn("no replacement within", stops.outcome)

    def test_an_unknown_request_ends_nothing(self):
        stops, commands = self.ended(["abc"], wanted=TASK + " everything")
        self.assertIn("not a task id", stops.outcome)
        self.assertEqual(commands, [])

    def test_the_gateway_s_record_must_hold_the_expected_ends(self):
        good = {name: [{"run": str(n), "ends": ends} for n, ends in enumerate(expected)]
                for name, expected in everyday.EXPECTED.items()}
        stops = Mock(kills=6, quick=1, outcome=None)
        stops.finish.return_value = stops
        with patch.object(everyday, "_stops", stops):
            everyday.verify_result({"TQA_EVERYDAY_RUNS": json.dumps(good)})
            # A run that began anew instead of going on leaves one run more.
            bad = dict(good, stops=[{"run": "0", "ends": []}] + good["stops"])
            with self.assertRaisesRegex(AssertionError, "stops: "):
                everyday.verify_result({"TQA_EVERYDAY_RUNS": json.dumps(bad)})
            for kills, quick in ((5, 1), (6, 0)):
                stops.kills, stops.quick = kills, quick
                with self.assertRaisesRegex(AssertionError, "Expected 5 stops"):
                    everyday.verify_result({"TQA_EVERYDAY_RUNS": json.dumps(good)})


if __name__ == "__main__":
    unittest.main()
