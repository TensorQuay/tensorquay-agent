#!/usr/bin/env python3
"""Names the tests of a nextest run that passed only on their second try, and fails what may not pass so (TK-U-068, TEST-PLAN
section 19).

Usage: flaky_tests.py <junit.xml> [--most N] [--changed <file names, one a line>] [--known <list>]

On GitHub's shared runners a rare race of one test among thousands made a whole run red. So the gateway's contracts get one second
try there, and this names each test that needed it, with its first failure: as a warning, and in the run's summary. The job fails when
- the first try hung, crashed or ended in any way but a plain failure: that is no small race;
- the test stands in a file that this change touches: a new race is found cheapest where it comes in;
- it is on the list of known races for more than seven days;
- more than N tests (2) needed it;
- the report isn't there, can't be read or has no test in it.
A test that failed twice is the run's own red.
"""

import argparse
import os
import pathlib
import re
import sys
import xml.etree.ElementTree as ElementTree
from datetime import date, timedelta

SECOND_TRY = ("flakyFailure", "flakyError")
PLAIN = "test failure with exit code"
LONGEST = 300
DAYS = 7


class Unreadable(Exception):
    """Something this reads isn't what it has to be."""


def one_line(message):
    """A failure's message without what would end its line, and without a database's address."""
    message = re.sub(r"postgres(ql)?://\S+", "<database>", " ".join(message.split()))
    return message if len(message) <= LONGEST else message[:LONGEST] + " …"


def failure(first):
    """What the first try said: the whole of it, as nextest's `message` stops at the line it panicked in."""
    return (first.text or "").split("note: run with", 1)[0].strip() or first.get("message") or "no words"


class Named:
    """A test that passed only on its second try."""

    def __init__(self, case, first):
        self.binary, self.test = case.get("classname", ""), case.get("name", "")
        self.kind = first.get("type", "")
        self.said = one_line(failure(first))
        self.name = f"{self.binary} {self.test}".strip()

    def file(self):
        """The file of an integration test, `crate::binary`; none for a test inside the crate."""
        crate, _, binary = self.binary.partition("::")
        return f"crates/{crate}/tests/{binary}.rs" if binary else None


def second_tries(path):
    """The tests that passed on their second try."""
    try:
        cases = list(ElementTree.parse(path).getroot().iter("testcase"))
    except (OSError, ElementTree.ParseError) as error:
        raise Unreadable(f"the test report can't be read: {error}") from error
    if not cases:
        raise Unreadable(f"the test report {path} has no test in it")
    found = []
    for case in cases:
        first = next((case.find(kind) for kind in SECOND_TRY if case.find(kind) is not None), None)
        if first is not None:
            found.append(Named(case, first))
    return sorted(found, key=lambda named: named.name)


def known_races(path, today):
    """The list of known races: for each test the day it was first named and what is known of it."""
    known = {}
    try:
        lines = path.read_text(encoding="utf-8").splitlines()
    except OSError as error:
        raise Unreadable(f"the list of known races can't be read: {error}") from error
    for number, line in enumerate(lines, 1):
        if not line.strip() or line.startswith("#"):
            continue
        parts = line.split(None, 2)
        try:
            test, day, words = parts[0], date.fromisoformat(parts[1]), parts[2]
        except (IndexError, ValueError) as error:
            raise Unreadable(f"{path}, line {number}: a test, its day and what is known, please") from error
        # One day ahead is fine: the runner's clock is UTC, and the line may have been written east of it.
        if test in known or day > today + timedelta(days=1):
            raise Unreadable(f"{path}, line {number}: {test} stands there twice, or its day is still to come")
        known[test] = (day, words)
    return known


def command(text):
    """Text inside a workflow command (`::warning ::text`)."""
    return text.replace("%", "%25").replace("\r", "%0D").replace("\n", "%0A")


def cell(text):
    """Text inside a table of the summary."""
    return text.replace("\\", "\\\\").replace("|", "\\|").replace("`", "'").replace("<", "&lt;")


def refused(found, most, changed, known, today):
    """Why the job fails, one reason a line."""
    for named in found:
        if not named.kind.startswith(PLAIN):
            yield f"{named.name}: {named.kind or 'no plain failure'}: a hang or a crash is no small race"
        if named.file() in changed:
            yield f"{named.name}: its file is changed here, so it has to pass at once"
        day, _ = known.get(named.test, (today, ""))
        if (today - day).days > DAYS:
            yield f"{named.name}: known since {day}, more than {DAYS} days without a cure"
    if len(found) > most:
        yield f"{len(found)} tests needed a second try, at most {most} may"


def main(arguments, summary=None, output=None):
    parser = argparse.ArgumentParser(description="Names the tests that passed only on their second try.")
    parser.add_argument("report", type=pathlib.Path)
    parser.add_argument("--most", type=int, default=2)
    parser.add_argument("--changed", type=pathlib.Path)
    parser.add_argument("--known", type=pathlib.Path)
    parser.add_argument("--today", type=date.fromisoformat, default=date.today())
    options = parser.parse_args(arguments)
    try:
        found = second_tries(options.report)
        known = known_races(options.known, options.today) if options.known else {}
        changed = set(options.changed.read_text(encoding="utf-8").splitlines()) if options.changed else set()
    except (Unreadable, OSError) as error:
        print(f"::error ::{command(str(error))}", file=sys.stderr)
        return 2
    if not found:
        print("no test needed a second try")
        return 0
    rows = []
    for named in found:
        about = known.get(named.test)
        listed = f"known since {about[0]}: {about[1]}" if about else "not on the list of known races: put it there today"
        print(f"::warning title=Passed only on the second try::{command(f'{named.name}: {named.said} ({listed})')}")
        rows.append(f"| {cell(named.name)} | {cell(named.said)} | {cell(listed)} |\n")
    if summary:
        with open(summary, "a", encoding="utf-8") as file:
            file.write("### Passed only on the second try\n\n| Test | Its first failure | |\n|---|---|---|\n")
            file.writelines(rows)
            file.write("\nEach is a race: of the test, or of the program. Until its cause is known it counts as the program's (TEST-PLAN section 19).\n")
    if output:
        with open(output, "a", encoding="utf-8") as file:
            file.write("named=true\n")
    reasons = list(refused(found, options.most, changed, known, options.today))
    for reason in reasons:
        print(f"::error ::{command(reason)}", file=sys.stderr)
    return 1 if reasons else 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:], os.environ.get("GITHUB_STEP_SUMMARY"), os.environ.get("GITHUB_OUTPUT")))
