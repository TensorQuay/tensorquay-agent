#!/usr/bin/env python3
"""G-16 (TK-U-070): every test that a plain run leaves out has a place where it does run, or the gate fails.

`tools/skipped-tests.toml` names that place, its lane, for each reason a test gives for being skipped: a job on GitHub,
a step of the release run, or a run by hand. The code is read, never run, for Rust's `#[ignore]`, Playwright's and
Vitest's skips, unittest's skips, the browser suites, and the options and cases of the stack drivers: a suite, a case or
an option that no lane names is a test nobody runs, and a green run doesn't show it.

A GitHub lane is checked against its workflow. A step of the release run is a row of the test plan's section 1b with the
day of its last green run. That day is judged only with `--release VERSION`, by the person who makes the release: none may
be older than the release before it. A pull request never fails because time went by or because we haven't run a step.

`--logs DIRECTORY [DAYS]` reads the runs' logs instead: it names each test that was skipped, or is left out by the code,
and passed in none of them. Only that look finds a test whose reason is named but never true. Stdlib only."""

import argparse
import ast
from collections import defaultdict
from datetime import date, datetime
from fnmatch import fnmatchcase
from pathlib import Path
import re
import sys
import time
import tomllib

LIST = "tools/skipped-tests.toml"
PLAN = "docs/TEST-PLAN.md"
SUITES = "web/playwright.stack.config.ts"
DRIVERS = ("crates/tqa-sandbox/tests", "crates/tqa-sandbox/tests/egress", "deploy/tests", "deploy/firecracker",
           "tests/e2e")
PYTHON = ("deploy", "images", "tools", "tests/e2e", "crates")
OUTSIDE = {".git", "target", "node_modules", ".next", "__pycache__", "fixtures"}
# In a lane's place: what is no test, and a test that waits for something the product doesn't have yet.
NOT_A_TEST, NOT_YET = "not a test: ", "not yet: "
# `#[ignore]`, `#[ignore = "…"]`, and either inside `#[cfg_attr(…, ignore)]`.
IGNORE = re.compile(r'^[ \t]*#\[(?:cfg_attr\([^\]"]*,\s*)?ignore\b(?:\s*=\s*"((?:[^"\\]|\\.)*)")?[^\]]*\]', re.M)
# The test's own name: a macro that writes tests has `fn $name`, and its names are its callers'.
FUNCTION = re.compile(r"\bfn\s+(\$?\w+)")
WEB_SKIP = re.compile(r"\b(?:test|it|describe|suite)(?:\.\w+)*?\.(?:skip|fixme|todo|skipIf|runIf)\s*\(")
STRING = re.compile(r'"((?:[^"\\\n]|\\.)*)"|\'((?:[^\'\\\n]|\\.)*)\'|`((?:[^`\\]|\\.)*)`')


class Skip:
    """A test, or a group of them, that a plain run leaves out."""

    def __init__(self, kind, path, line, reason, names=()):
        self.kind, self.path, self.line, self.reason, self.names = kind, path, line, reason, tuple(names)

    def __str__(self):
        return f"{self.path}:{self.line}: {self.reason or 'no reason given'}"


def files(root, folder, suffixes):
    base = Path(root, folder)
    for path in sorted(base.rglob("*")) if base.is_dir() else ():
        inside = path.relative_to(root)
        if path.suffix in suffixes and not OUTSIDE & set(inside.parts) and path.is_file():
            yield inside.as_posix(), path.read_text(encoding="utf-8")


def rust_skips(root):
    for path, text in files(root, "crates", {".rs"}):
        for match in IGNORE.finditer(text):
            name = FUNCTION.search(text, match.end())
            yield Skip("rust", path, text.count("\n", 0, match.start()) + 1, match[1] or "",
                       [name[1]] if name and not name[1].startswith("$") else [])


def argument_end(text, start):
    """The end of the call whose arguments begin at `start`; brackets inside strings don't count."""
    depth, at = 1, start
    while at < len(text) and depth:
        string = STRING.match(text, at)
        if string:
            at = string.end()
            continue
        depth += (text[at] in "([{") - (text[at] in ")]}")
        at += 1
    return at


def web_skips(root):
    for path, text in files(root, "web", {".ts", ".tsx"}):
        if not re.search(r"\.(spec|test)\.tsx?$", path):
            continue
        for match in WEB_SKIP.finditer(text):
            inside = text[match.end():argument_end(text, match.end())]
            strings = [next(part for part in found.groups() if part is not None) for found in STRING.finditer(inside)]
            # `test.skip(condition, "reason")`: the last string of a call that has a condition before it.
            last = strings[-1] if strings and re.search(r",\s*[\"'`]", inside) else ""
            yield Skip("web", path, text.count("\n", 0, match.start()) + 1, last)


def python_skips(root):
    for folder in PYTHON:
        for path, text in files(root, folder, {".py"}):
            if "kip" not in text:
                continue
            for node in ast.walk(ast.parse(text)):
                if not isinstance(node, ast.Call):
                    continue
                name = getattr(node.func, "attr", getattr(node.func, "id", ""))
                if name not in ("skip", "skipIf", "skipUnless", "skipTest", "SkipTest"):
                    continue
                last = node.args[-1] if node.args else None
                reason = last.value if isinstance(last, ast.Constant) and isinstance(last.value, str) else ""
                yield Skip("python", path, node.lineno, reason)


def suites(root):
    """The browser suites and their files, from the stack config."""
    path = Path(root, SUITES)
    if not path.is_file():
        return {}
    code = re.sub(r"^\s*//.*$", "", path.read_text(encoding="utf-8"), flags=re.M)
    body = re.search(r"\bSUITES\b[^=]*=\s*\{(.*?)\n\};", code, re.S)
    if not body:
        raise ValueError(f"{SUITES}: the list SUITES can't be read")
    return {name: re.findall(r'"([^"]+\.spec\.ts)"', value) for name, value in
            re.findall(r'"?([\w-]+)"?\s*:\s*(\[[^\]]*\]|"[^"]*")', body[1])}


def constants(node, tree):
    """The words of a `choices=`: a literal, the name of one at the top of the file, or `sorted(…)` of it."""
    if isinstance(node, ast.Call) and getattr(node.func, "id", "") in ("sorted", "list", "tuple") and node.args:
        return constants(node.args[0], tree)
    if isinstance(node, ast.Name):
        for item in tree.body:
            if isinstance(item, ast.Assign) and any(getattr(one, "id", "") == node.id for one in item.targets):
                return constants(item.value, tree)
        return []
    items = node.keys if isinstance(node, ast.Dict) else getattr(node, "elts", [])
    return [item.value for item in items if isinstance(item, ast.Constant) and isinstance(item.value, str)]


def driver_choices(root):
    """Every driver run by its name: `driver word` for each case and option, and `driver` where it has no cases."""
    found = {}
    for folder in DRIVERS:
        for path in sorted(Path(root, folder).glob("*.py")):
            text = path.read_text(encoding="utf-8")
            if path.name.startswith("test_") or "__main__" not in text:
                continue
            tree, cases = ast.parse(text), False
            for node in ast.walk(tree):
                words = []
                if isinstance(node, ast.Call) and getattr(node.func, "attr", "") == "add_argument" and node.args:
                    name = node.args[0].value if isinstance(node.args[0], ast.Constant) else ""
                    choices = next((one.value for one in node.keywords if one.arg == "choices"), None)
                    chosen = constants(choices, tree) if choices is not None else []
                    if name.startswith("--"):
                        words = [f"{name} {word}" for word in chosen] or [name]
                    else:
                        words = chosen
                elif isinstance(node, ast.Compare) and "sys.argv" in ast.unparse(node):
                    texts = [one.value for one in ast.walk(node) if isinstance(one, ast.Constant)
                             and isinstance(one.value, str)]
                    words = [" ".join(texts)] if texts and texts[0].startswith("--") else texts
                    if any(getattr(one, "id", "") == "CASES" for one in ast.walk(node)):
                        words = constants(ast.Name(id="CASES"), tree)
                cases = cases or any(not word.startswith("--") for word in words)
                for word in words:
                    found.setdefault(f"{path.name} {word}", f"{path.relative_to(root).as_posix()}:{node.lineno}")
            if not cases:
                found[path.name] = f"{path.relative_to(root).as_posix()}:1"
    return found


def option(choice):
    """The option or case of a `driver word`, without the option's value."""
    return (choice.split(" ") + [""])[1]


def commands(text):
    """A workflow's text without its comments, its continued lines joined."""
    text = re.sub(r"^\s*#.*$", "", text, flags=re.M)
    return re.sub(r"\s+", " ", re.sub(r"\\\n", " ", text))


def excluded(text):
    """The test programs that a workflow's `skip=` lines leave out."""
    lines = re.findall(r"^\s*skip\+?=.*$", text, re.M)
    return {name for line in lines for name in re.findall(r"\bbinary\((\w+)\)", line)}


def release_before(root, version):
    """The day of the newest release in CHANGELOG.md that isn't `version` itself."""
    text = Path(root, "CHANGELOG.md").read_text(encoding="utf-8")
    headings = re.findall(r"^## (\d[\d.]*) \((\d{1,2} \w+ \d{4})\)", text, re.M)
    return next((datetime.strptime(day, "%d %B %Y").date() for name, day in headings if name != version), date.min)


def plan_rows(root):
    """The release run's steps and the runs by hand: `{name: last run}`, from the test plan's section 1b."""
    text = Path(root, PLAN).read_text(encoding="utf-8")
    section = re.search(r"^## 1b\. .*?(?=^## |\Z)", text, re.M | re.S)
    rows = re.findall(r"^\| `([^`]+)` \| (release run|by hand) \|.*\| ([^|]+) \|$", section[0] if section else "", re.M)
    return {(how, name): last.strip() for name, how, last in rows}


class Lanes:
    """The list's lanes, each checked where it claims to be."""

    def __init__(self, root, named, release=None):
        self.root, self.named, self.used, self.problems = root, named, set(), []
        self.rows, self.taken, self.texts = plan_rows(root), set(), {}
        self.oldest = release_before(root, release) if release else date.min
        self.checked = {name: self.check(name, where) for name, where in named.items()}

    def text(self, workflow):
        if workflow not in self.texts:
            path = Path(self.root, ".github/workflows", workflow)
            self.texts[workflow] = path.read_text(encoding="utf-8") if path.is_file() else ""
        return self.texts[workflow]

    def check(self, name, where):
        """Whether the lane is there; what is wrong with it goes to the problems."""
        how, _, what = where.partition(": ")
        if how.endswith(".yml"):
            if commands(what) not in commands(self.text(how)):
                self.problems.append(f"{LIST}: lane {name}: .github/workflows/{how} doesn't run `{what}`")
                return False
            return True
        if (how, what) not in self.rows:
            known = how in ("release run", "by hand")
            self.problems.append(f"{LIST}: lane {name}: " + (f"{PLAN} section 1b has no row `{what}` for a {how}"
                                                             if known else f"unknown place: {where}"))
            return False
        self.taken.add((how, what))
        if how == "release run":
            last = self.rows[how, what]
            if last == "never":
                if self.oldest > date.min:
                    self.problems.append(f"{PLAN} section 1b: `{what}` has never run: run it, then write its day")
                return True
            try:
                day = datetime.strptime(last, "%d %b %Y").date()
            except ValueError:
                self.problems.append(f"{PLAN} section 1b: `{what}`: its last run isn't a day like 28 Dec 2026: {last}")
                return False
            if day < self.oldest:
                self.problems.append(f"{PLAN} section 1b: `{what}` last ran on {last}, before the release of "
                                     f"{self.oldest:%d %b %Y}: run it, then write its day")
        return True

    def hold(self, lanes, what, program=None):
        """`what` must have a lane that is there and, on GitHub, doesn't leave its program out."""
        if isinstance(lanes, str):
            lanes = [lanes]
        if len(lanes) == 1 and re.match(f"(?:{NOT_A_TEST}|{NOT_YET}).", lanes[0]):
            return
        if not lanes:
            self.problems.append(f"{what}: no lane")
        for lane in lanes:
            if lane not in self.named:
                self.problems.append(f"{what}: {LIST} has no lane {lane}")
                continue
            self.used.add(lane)
            workflow = self.named[lane].partition(": ")[0]
            if program and workflow.endswith(".yml") and program in excluded(self.text(workflow)):
                self.problems.append(f"{what}: .github/workflows/{workflow} leaves {program} out (its `skip`)")


def program_of(path):
    """A Rust test program's name: `crates/x/tests/name.rs`, or a module of it in `tests/name/`."""
    parts = Path(path).parts
    return parts[3].removesuffix(".rs") if len(parts) > 3 and parts[2] == "tests" else None


def matching(entry, skip):
    return (entry.get("kind") == skip.kind and any(fnmatchcase(skip.reason, one) for one in entry.get("reasons", []))
            and any(fnmatchcase(skip.path, one) for one in entry.get("files", ["*"])))


def all_skips(root):
    return [*rust_skips(root), *web_skips(root), *python_skips(root)]


def check_tree(root, release=None):
    """Every problem in the tree at `root`; for the release `release`, also each step that hasn't run since the last one."""
    listed = tomllib.loads(Path(root, LIST).read_text(encoding="utf-8"))
    lanes = Lanes(root, listed.get("lanes", {}), release)
    problems, entries, used = lanes.problems, listed.get("skip", []), set()
    stack = suites(root)
    in_suite = {f"web/e2e/{name}" for names in stack.values() for name in names}
    for skip in all_skips(root):
        # A stack suite's own case runs with its suite, which has its lane below; every other reason stands in the list.
        own = skip.path in in_suite and any(fnmatchcase(skip.reason, one) for one in listed.get("own-suite", []))
        hits = [number for number, entry in enumerate(entries) if matching(entry, skip)]
        used.update(hits)
        if not hits and not own:
            problems.append(f"{skip}: skipped, and {LIST} names no lane for it")
        for number in hits:
            lanes.hold(entries[number].get("lanes", []), str(skip), program_of(skip.path))
    for number, entry in enumerate(entries):
        if number not in used:
            problems.append(f"{LIST}: no test is skipped for {entry.get('reasons')} any more: remove the entry")
    held(lanes, listed.get("suites", {}), {name: SUITES for name in stack}, "suites", "browser suite")
    for path, _ in files(root, "web/e2e", {".ts"}):
        if path.endswith("-stack.spec.ts") and path not in in_suite:
            problems.append(f"{path}: in no suite of {SUITES}, so no run plays it")
    choices, tuning = driver_choices(root), set(listed.get("tuning", []))
    chosen = {name: where for name, where in choices.items() if option(name) not in tuning}
    drivers = defaultdict(list)
    for lane, names in listed.get("drivers", {}).items():
        for name in names:
            drivers[name].append(lane)
    held(lanes, drivers, chosen, "drivers", "driver")
    for word in sorted(tuning - {option(name) for name in choices}):
        problems.append(f"{LIST}: tuning: no driver has {word} any more")
    for name in sorted(set(lanes.named) - lanes.used):
        problems.append(f"{LIST}: lane {name} is used by nothing")
    for how, name in sorted(set(lanes.rows) - lanes.taken):
        problems.append(f"{PLAN} section 1b: `{name}` is no lane of {LIST}")
    return list(dict.fromkeys(problems))


def held(lanes, named, there, table, what):
    """Everything in `there` has a lane in the list's `table`, and the table names nothing else."""
    for name, where in sorted(there.items()):
        if name not in named:
            lanes.problems.append(f"{where}: {what} {name}: {LIST} [{table}] names no lane for it")
        else:
            lanes.hold(named[name], f"{where}: {what} {name}", None)
    for name in sorted(set(named) - set(there)):
        lanes.problems.append(f"{LIST} [{table}]: {name} isn't there any more")


COLOUR = re.compile(r"\x1b\[[0-9;]*m")
# Playwright's list: `  ✓  12 [chromium] › e2e/x.spec.ts:10:5 › a title (1.2s)`, `-` for a skipped case.
BROWSER = re.compile(r"^\s*(✓|-|✘)\s+\d+ (?:\[[^\]]+\] › )?(?:e2e/)?([\w-]+\.spec\.ts):\d+:\d+ › (.*?)(?: \([\d.]+m?s?\))?$")
CARGO = re.compile(r"^test (\S+) \.\.\. ok$")
NEXTEST = re.compile(r"^\s*(?:PASS|SLOW) \[.*?\] (?:\([\s\d/]+\) )?(\S+) (\S+)$")


def still_named(root, spec, title):
    """Whether the browser spec still has a case of this title; `${…}` in its text stands for anything."""
    text = Path(root, "web/e2e", spec).read_text(encoding="utf-8")
    texts = [next(part for part in found.groups() if part is not None) for found in STRING.finditer(text)]
    last = title.split(" › ")[-1]
    return any(re.fullmatch(".+".join(map(re.escape, re.split(r"\$\{[^}]*\}", one))), last) for one in texts if one)


def look_at_logs(root, folder, days):
    """Each test that is left out and passed in no log of the last `days` days."""
    listed = tomllib.loads(Path(root, LIST).read_text(encoding="utf-8"))
    quiet = [entry for entry in listed.get("skip", []) if "".join(entry.get("lanes", [])).startswith((NOT_A_TEST, NOT_YET))]
    passed, skipped, rust, read = set(), {}, set(), 0
    for log in sorted(Path(folder).glob("*.log")):
        if log.stat().st_mtime < time.time() - days * 86400:
            continue
        read += 1
        for line in log.read_text(encoding="utf-8", errors="replace").splitlines():
            line = COLOUR.sub("", line)
            if found := BROWSER.match(line):
                sign, *case = found.groups()
                passed.add(tuple(case)) if sign == "✓" else skipped.setdefault(tuple(case), log.name)
            elif found := NEXTEST.match(line):
                rust.add((found[1].split("::")[0], found[2].rsplit("::", 1)[-1]))
            elif found := CARGO.match(line):
                rust.add(("", found[1].rsplit("::", 1)[-1]))
    never = defaultdict(list)
    no_test = {skip.path for skip in web_skips(root) if any(matching(entry, skip) for entry in quiet)}
    for (spec, title), log in sorted(skipped.items()):
        if (spec, title) not in passed and f"web/e2e/{spec}" not in no_test and Path(root, "web/e2e", spec).is_file()\
                and still_named(root, spec, title):
            never[f"web/e2e/{spec}"].append(f"{title} (skipped in {log})")
    for skip in rust_skips(root):
        crate = Path(skip.path).parts[1]
        if any(matching(entry, skip) for entry in quiet):
            continue
        lanes = [lane for entry in listed["skip"] if matching(entry, skip) for lane in entry["lanes"]]
        never[skip.path] += [f"{name} (lane: {', '.join(lanes)})" for name in skip.names
                             if not {(crate, name), ("", name)} & rust]
    return read, never


def main():
    parser = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    parser.add_argument("--logs", nargs="+", metavar=("DIRECTORY", "DAYS"))
    parser.add_argument("--release", metavar="VERSION")
    options, root = parser.parse_args(), Path(__file__).resolve().parents[1]
    if options.logs:
        read, never = look_at_logs(root, options.logs[0], float(options.logs[1]) if len(options.logs) > 1 else 14)
        for path, cases in sorted((path, cases) for path, cases in never.items() if cases):
            print(f"NEVER PASSED {path}", *(f"    {case}" for case in cases), sep="\n")
        total = sum(map(len, never.values()))
        print(f"{read} logs read; {total} tests that are left out passed in none of them")
        return 1 if total or not read else 0
    problems = check_tree(root, options.release)
    print(*problems, sep="\n", file=sys.stderr) if problems else print("Every skipped test has a lane")
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
