"""One confirmed installation, from the second identity check to the closing inventory."""
import json
import os
from pathlib import Path
import shlex
import subprocess
import sys

import shell
import upgrade_backup as backup
import upgrade_images as images
import upgrade_look as look
import upgrade_start
from upgrade_look import require

FAILED = (shell.Refused, shell.StepFailed, OSError, ValueError, LookupError, TypeError, AttributeError,
          RuntimeError, EOFError, subprocess.SubprocessError, KeyboardInterrupt)
PSQL = ("psql", "-XAt", "-U", "tqa", "-d", "gateway", "-c")
CLUSTER = "SELECT system_identifier FROM pg_control_system()"


def manual_return(attempt):
    return (
        "The return recorded in .tqa-upgrade.json stopped before the restore was verified. Keep all copies.\n"
        "See deploy/README.md, To go back after an incomplete automatic return. Skip the general step 3.\n"
        "Do not drop the current database. Use the fresh database reserved for this attempt.\n"
        f"fresh={attempt['fresh']}\nprior={attempt['prior']}\n"
        "After a verified restore and rename, move the task logs aside, start the earlier release and check readiness."
    )


def volume(item):
    names = [m.get("Name") for m in item["Mounts"] if m["Destination"] == "/var/lib/postgresql"]
    require(len(names) == 1 and names[0], "Check the Postgres volume.")
    return names[0]


def command(*args):
    return " ".join(shlex.quote(str(arg)) for arg in args)


def warn(snapshot):
    print("Going back undoes changes to tasks, messages, accounts, sign-ins, passwords, tokens and settings since",
          snapshot + ".")
    print("Access revoked since then comes back.")
    print("Workspace files stay as they are. Deleted files will still be missing.")


def configuration_reason(detail):
    known = ("configuration exceeds 64 KiB", "the configuration file cannot be read",
             "the configuration file does not exist", "the configuration path is not a regular file",
             "invalid configuration", "unknown field", "duplicate field", "missing field", "invalid type")
    return next((phrase for phrase in known if phrase in detail), "Review the configuration before upgrading.")


def diagnostics(plan):
    try:
        raw = plan.system.run(*plan.compose, "logs", "--no-color", "--tail", "40", "gateway")
        sensitive = [line.partition("=")[2] for line in plan.system.read(plan.folder / "compose.env").splitlines()
                     if any(key in line.partition("=")[0] for key in ("PASSWORD", "TOKEN", "SECRET", "KEY", "URL"))]
        safe = shell.redact(raw, os.environ, extra=sensitive)
        known = ("connection refused", "permission denied", "no space left on device", "migration failed",
                 "invalid configuration", "address already in use", "no such file or directory", "out of memory")
        reported = set()
        withheld = 0
        for line in safe.lower().splitlines()[-40:]:
            matches = [phrase for phrase in known if phrase in line]
            if not matches:
                withheld += 1
            for phrase in matches:
                if phrase not in reported:
                    print("Gateway:", phrase)
                    reported.add(phrase)
        if withheld:
            print("Gateway:", withheld, "line withheld." if withheld == 1 else "lines withheld.")
    except FAILED:
        print("Gateway logs are unavailable.")


def cleanup_commands(plan):
    journal = plan.journal
    print("Only after recovery and checking tasks, remove unneeded copies by hand.")
    holds = journal.data["tags"]["holds"]
    print("Removing a last tag can remove the local image." if holds else "No holding tags.")
    for name, uid in holds.items():
        try:
            if images.tag_id(plan.system, name) == uid:
                print(command("docker", "image", "rm", "--no-prune", name))
                continue
        except FAILED:
            pass
        print("Check the ownership of", name)
    finished = journal.directory == journal.finished
    if finished:
        print("No unfinished backups.")
        print("Verified backup:", journal.finished)
        print("Keep it until you have checked your tasks. It holds copies of keys.")
    else:
        print("Even unfinished backups can contain copies of keys.")
    if journal.directory.is_dir() and not journal.directory.is_symlink():
        removal = command("rm", "-r", "--", journal.directory)
        if finished:
            print("When you no longer need to go back, run", removal)
        else:
            print(removal)
    else:
        print("Check the backup directory before cleanup.")


def report(plan):
    journal = plan.journal
    if journal.closed:
        cleanup_commands(plan)
    else:
        print("Keep the recovery journal in", journal.directory)
        print("The folder may contain copies of keys.")
        holds = journal.data["tags"]["holds"]
        if not holds:
            print("No holding tags.")
        for tag in holds:
            print("Keep holding tag", tag)
    if not plan.retained:
        print("No retained databases or runtime-state directories.")
    for line in plan.retained:
        print(line)


class Plan:
    def __init__(self, system, folder, parent, args, current, target, options, facts):
        self.system, self.folder, self.parent, self.args = system, folder, parent, args
        self.current, self.target, self.options = current, target, options
        self.project, self.port, self.address = facts["project"], facts["port"], facts["address"]
        self.compose = facts["compose"][:-1] + [str(system.repository / look.FILE)]
        self.postgres = self.compose + ["exec", "-T", "postgres"]
        self.old_blob = facts["old"].encode()
        self.message = "Could not begin the upgrade."
        self.stopped = self.edited = self.ready = self.uncertain = False
        self.temps, self.retained = [], []
        self.original = {n: backup.fingerprint(folder / n) for n in backup.FILES[:3]}
        backup.edits(folder, dict(facts["env"], TQA_RUNTIME_IMAGE=facts["runtime"]))
        stack = system.services(self.project)
        require(all(stack[n]["Id"] == facts["services"][n]["Id"] and
                    stack[n]["Image"] == facts["services"][n]["Image"] for n in ("web", "gateway", "postgres")),
                "A service changed while waiting. Check again.")
        self.pg = stack["postgres"]
        previous, _ = look.pin(facts["old"])
        desired, _ = look.pin(system.read(system.repository / look.FILE))
        if desired != previous:
            self.verify_volume(self.pg)
        cluster = system.run(*self.postgres, *PSQL, CLUSTER)
        require(cluster.isdigit(), "Check the project's Postgres cluster identifier.")
        identity = dict(folder=str(folder), project=self.project, instance=facts["instance"],
                        volume=volume(self.pg), cluster=cluster)
        pins = dict(image_id=self.pg["Image"], digest=previous, target_digest=desired, target_image_id=None,
                    server_version=facts["version"], server_version_num=facts["number"])
        roles, tags = images.inventory(system, facts, current, target, options)
        switches = {key: "--" + key in options for key in ("workstation", "desktop", "fake-model")}
        self.initial = {"from": current, "to": target, "options": switches, "installation": identity,
                        "postgres": pins, "images": roles, "tags": tags}

    def same_files(self):
        require(all(backup.fingerprint(self.folder / name) == original for name, original in self.original.items()),
                "The installation files changed during the upgrade.")

    def resolve_postgres(self):
        saved = self.journal.data["postgres"]
        target = saved["target_digest"]
        self.journal.intent("resolve-postgres", digest=target)
        if target != saved["digest"]:
            self.system.run("docker", "pull", "--quiet", target, timeout=1800)
        record = look.image(self.system, target, "postgres")
        require("PG_MAJOR=" + str(saved["server_version_num"] // 10000) in record["Config"]["Env"],
                "Check the target Postgres major version.")
        saved["target_image_id"] = record["Id"]
        self.journal.done("resolve-postgres")

    def verify_volume(self, pg):
        # A successful health probe on a newly initialised cluster would be too late.
        actual = volume(pg)
        model = json.loads(self.system.run(*self.compose, "config", "--format", "json"))
        mounts = [v for v in model["services"]["postgres"]["volumes"] if v["target"] == "/var/lib/postgresql"]
        require(len(mounts) == 1 and mounts[0]["type"] == "volume" and
                model["volumes"][mounts[0]["source"]]["name"] == actual,
                "The new Postgres service would use a different volume. Check the Compose file.")
        record, = json.loads(self.system.run("docker", "volume", "inspect", actual))
        labels = record.get("Labels") or {}
        require(record["Name"] == actual and labels.get(look.LABEL + "project") == self.project and
                labels.get(look.LABEL + "volume") == mounts[0]["source"], "Check the Postgres volume's project labels.")

    def database_identity(self):
        postgres = self.system.services(self.project)["postgres"]
        saved = self.journal.data["installation"]
        require(volume(postgres) == saved["volume"] and postgres["State"]["Health"]["Status"] == "healthy",
                "Check Postgres health and the original volume.")
        require(self.system.run(*self.postgres, *PSQL, CLUSTER) == saved["cluster"], "The Postgres cluster changed.")
        return postgres

    def postgres_image(self, returning=False):
        saved = self.journal.data["postgres"]
        desired = saved["image_id" if returning else "target_image_id"]
        pg = self.database_identity()
        if pg["Image"] == desired:
            return
        require(pg["Image"] == saved["target_image_id" if returning else "image_id"], "Check the Postgres image.")
        self.verify_volume(pg)
        self.journal.intent("postgres", before=pg["Image"], after=desired)
        self.system.run(*self.compose, "up", "-d", "--no-build", "--no-deps", "--force-recreate",
                        "--wait", "--wait-timeout", str(self.args.seconds), "postgres", timeout=self.args.seconds)
        pg = self.database_identity()
        require(pg["Image"] == desired, "Check the running Postgres image.")
        look.database(self.system, self.compose, pg, self.system.read(Path(self.compose[-1])), self.parent)
        self.journal.done("postgres")

    def stop(self):
        self.journal.intent("stop")
        self.stopped = True
        self.system.run(*self.compose, "stop", "web", "gateway")
        state = self.system.services(self.project)
        require(not any(state.get(n, {}).get("State", {}).get("Running") for n in ("web", "gateway")),
                "Unable to confirm the stop.")
        self.journal.done("stop")

    def observed(self):
        self.ready = True
        self.journal.done("ready")

    def start(self, old=False, existing=False):
        records = self.journal.data["images"]
        wanted = records["old" if old else "target"]
        floor = records["minimum" if old else "target_minimum"]
        ids = {role: item["id"] for role, item in wanted.items()}
        if not existing:
            self.journal.intent("start-old" if old else "start", images=ids)
        upgrade_start.start(self.system, self.compose, self.folder, ids, floor, self.port, self.args.seconds,
                            self.target if old else self.current, self.current if old else self.target,
                            not self.args.yes, (lambda: None) if old else self.observed, existing=existing)
        if not existing:
            self.journal.done("started-old" if old else "started")

    def replace(self, name, temp):
        path = self.folder / name
        expected = backup.fingerprint(temp)
        self.journal.intent("replace", name=name, before=self.original[name], after=expected)
        require(backup.fingerprint(path) == self.original[name], "The installation changed during the upgrade.")
        self.edited = True
        os.replace(temp, path)
        backup.sync_dir(self.folder)
        require(backup.fingerprint(path) == expected, "The file changed after replacement.")
        self.journal.done("replaced-" + name)

    def forward(self):
        self.message = "Could not protect the installed images."
        images.protect(self.system, self.journal)
        self.message = "Could not pull and verify the new images. Check registry access."
        values = images.pull(self.system, self.journal, self.options)
        self.resolve_postgres()
        self.message = "The new gateway rejected gateway.toml. Review its configuration before upgrading."
        self.same_files()
        env, config = backup.edits(self.folder, values)
        candidate = backup.stage(self.folder / "gateway.toml", config)
        self.temps.append(candidate)
        try:
            self.system.run("docker", "run", "--rm", "--network", "none", "--mount",
                            f"type=bind,src={candidate},dst=/etc/tqa/gateway.toml,readonly",
                            values["TQA_GATEWAY_IMAGE"], "check", "/etc/tqa/gateway.toml")
        except shell.StepFailed as error:
            self.message = "The new gateway rejected gateway.toml. " + configuration_reason(str(error))
            raise
        self.message = "Could not confirm the pause. Check the services and workspace copies."
        self.stop()
        pg = self.database_identity()
        self.message = "Could not verify the backup. Check space and wait for any workspace copy to finish."
        look.database(self.system, self.compose, pg, self.old_blob.decode(), self.parent)
        self.same_files()
        self.journal.capture(self.system.stream, self.postgres, self.old_blob)
        print("Verified backup:", self.journal.finished)
        print("The backup does not contain the workspaces' files.")
        self.message = "Could not replace the two configuration files safely."
        self.same_files()
        staged = backup.stage(self.folder / "compose.env", env)
        self.temps.append(staged)
        self.replace("compose.env", staged)
        self.replace("gateway.toml", candidate)
        self.message = "Check the Postgres image, volume and cluster identity."
        self.postgres_image()
        self.message = "The new release failed its start, readiness or image checks."
        self.uncertain = True
        try:
            self.start()
        except upgrade_start.FailedStart:
            self.uncertain = False
            raise
        self.journal.finish("upgraded")
        print("Upgraded to", self.target)
        print("Open", self.address, "and check Settings › Status and Settings › Environments.")
        print("Send a message in an existing task.")
        print("See deploy/README.md, To go back.")
        return 0

    def state(self):
        try:
            actual = self.system.services(self.project)
            for name in ("postgres", "gateway", "web"):
                state = actual.get(name, {}).get("State", {})
                print(name, "running" if state.get("Running") else "stopped or absent")
        except FAILED:
            print("Cannot verify which services run. Check Docker.")

    def recover(self):
        print(self.message, file=sys.stderr)
        diagnostics(self)
        if self.ready or self.uncertain:
            warn(self.journal.data["snapshot_at"])
            print("People may have used this release. Follow deploy/README.md, To go back, after checking their work.")
        elif self.edited:
            self.database_identity()
            from upgrade_return import go_back
            if self.args.yes or self.system.ask("Go back to the verified backup?"):
                return go_back(self)
        else:
            self.journal.compensating = True
            images.restore_tags(self.system, self.journal)
            if self.stopped:
                self.system.run(*self.compose, "start", "web", "gateway")
            self.start(old=True, existing=True)
            self.journal.finish("unchanged")
            print("Your installation runs as before.")
        return 3

    def execute(self):
        self.journal = backup.Journal(self.folder, self.parent, self.initial)
        try:
            result = self.forward()
        except FAILED:
            try:
                result = self.recover()
            except FAILED:
                print("Recovery is incomplete. Keep all copies.")
                result = 3
        finally:
            for temp in self.temps:
                try:
                    temp.unlink()
                except FileNotFoundError:
                    pass
                except OSError:
                    print("Check for a private staging file beside the installation files.")
        if result == 3:
            self.state()
            attempt = getattr(self.journal, "attempt", None)
            if attempt and not attempt["complete"]:
                print(manual_return(attempt))
            else:
                extra = [] if attempt else ["--check"]
                print("Next:", command("deploy/upgrade.sh", "--install-dir", self.folder,
                                       "--backup-dir", self.parent, *extra))
        report(self)
        return result


def apply(system, folder, parent, args, current, target, options, facts):
    return Plan(system, folder, parent, args, current, target, options, facts).execute()
