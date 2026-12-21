"""Return after a failed start. Keep the old database and prove the swap by OID, even after a restart."""
import json
import os
from pathlib import Path
import re
import stat

import install
import upgrade_backup as backup
from upgrade_change import FAILED, Plan, command, manual_return, report, warn
import upgrade_images as images
import upgrade_look as look
from upgrade_look import require

ADMIN = ("psql", "-XAt", "-v", "ON_ERROR_STOP=1", "-U", "tqa", "-d", "postgres", "-c")
STATE = "/install/storage/runtime-state"


def saved_compose(plan):
    plan.compose = ["docker", "compose", "-p", plan.project, "--env-file", str(plan.folder / "compose.env"),
                    "-f", str(plan.journal.finished / "docker.yml")]
    plan.postgres = plan.compose + ["exec", "-T", "postgres"]


def network(plan):
    names = plan.system.run("docker", "network", "ls", "-q", "--filter", "label=" + look.LABEL + "project=" + plan.project,
                            "--filter", "label=" + look.LABEL + "network=sandboxes").split()
    require(len(names) == 1, "Check the project's sandbox network.")
    item, = json.loads(plan.system.run("docker", "network", "inspect", names[0]))
    labels = item["Labels"]
    instance = plan.journal.data["installation"]["instance"]
    require(labels[look.LABEL + "project"] == plan.project and labels[look.LABEL + "network"] == "sandboxes"
            and labels["tqa.instance"] == instance and instance, "The sandbox network changed.")
    return instance


def verify(plan):
    journal = plan.journal
    data = journal.data
    require(journal.directory == journal.finished and data["verified"] is True, "Use a finished, verified snapshot.")
    backup.validate(journal.directory, data)
    saved_compose(plan)
    network(plan)
    pg = plan.database_identity()
    require(pg["Image"] in (data["postgres"]["image_id"], data["postgres"]["target_image_id"]),
            "Reconcile the running database image.")
    with (journal.finished / "gateway.dump").open("rb") as source:
        plan.system.stream([*plan.postgres, "pg_restore", "--file=/dev/null"], source=source)
    for role, item in data["images"]["old"].items():
        look.image(plan.system, item["id"], role, item["id"])
    look.image(plan.system, data["postgres"]["image_id"], "postgres", data["postgres"]["image_id"])
    for tag, uid in data["tags"]["holds"].items():
        require(images.tag_id(plan.system, tag) == uid, "Check the held image tags.")
    # The running pin can differ from the saved one until postgres_image has finished.
    current = data["postgres"]
    digest = current["digest"] if pg["Image"] == current["image_id"] else current["target_digest"]
    look.database(plan.system, plan.compose, pg, "image: " + digest, plan.parent)


def databases(plan):
    sql = "SELECT datname, oid FROM pg_database WHERE datname = 'gateway' OR datname LIKE 'gateway_%'"
    rows = plan.system.run(*plan.postgres, *ADMIN, sql).splitlines()
    found = dict(row.split("|") for row in rows)
    require("gateway" in found and all(oid.isdigit() for oid in found.values()), "Check the database names and IDs.")
    return found


def helper(plan, readonly=False):
    suffix = ",readonly" if readonly else ""
    return ["docker", "run", "--rm", "--network", "none", "--user", "0:0", "--mount",
            f"type=bind,source={plan.folder},target=/install{suffix}", install.TOYBOX]


def storage(plan):
    return set(plan.system.run(*helper(plan), "ls", "-1a", "/install/storage").splitlines())


def reserve(plan):
    journal = plan.journal
    suffix = journal.id.lower().replace("-", "_")
    names = dict(fresh="gateway_restore_" + suffix, prior="gateway_before_" + suffix,
                 state="runtime-state-before-" + suffix)
    found = databases(plan)
    require(not {names["fresh"], names["prior"]} & found.keys() and names["state"] not in storage(plan),
            "Check the reserved database and storage names.")
    attempt = dict(names, original=found["gateway"], restored=None, complete=False, port=plan.port)
    journal.attempt = attempt
    journal.locate()
    return attempt


def restore_database(plan, attempt):
    journal = plan.journal
    fresh = attempt["fresh"]
    journal.intent("create", database=fresh)
    plan.system.run(*plan.postgres, "createdb", "-U", "tqa", "-O", "tqa", fresh)
    attempt["restored"] = databases(plan)[fresh]
    journal.locate()
    journal.done("create")
    journal.intent("restore", database=fresh, oid=attempt["restored"])
    with (journal.finished / "gateway.dump").open("rb") as source:
        plan.system.stream([*plan.postgres, "pg_restore", "-U", "tqa", "--exit-on-error", "-d", fresh], source=source)
    require(databases(plan)[fresh] == attempt["restored"], "Check the restored database identity.")
    attempt["complete"] = True
    journal.locate()
    journal.done("restore")


def swap(plan, attempt):
    original, restored = attempt["original"], attempt["restored"]
    prior, fresh = attempt["prior"], attempt["fresh"]
    require(attempt["complete"] is True and restored and original != restored, "The new database is incomplete.")
    before = databases(plan)
    if before.get("gateway") == original and before.get(fresh) == restored and prior not in before:
        plan.journal.intent("swap", original=original, restored=restored, prior=prior, fresh=fresh)
        sql = (f"BEGIN; ALTER DATABASE gateway RENAME TO {prior}; "
               f"ALTER DATABASE {fresh} RENAME TO gateway; COMMIT;")
        plan.system.run(*plan.postgres, *ADMIN, sql)
    after = databases(plan)
    require(after["gateway"] == restored and after.get(prior) == original and fresh not in after,
            "Database identities do not match the saved rename. Keep both copies.")
    if "swap" not in plan.journal.data["steps"]:
        plan.journal.done("swap")


def end_tasks(plan):
    instance = network(plan)
    search = ["docker", "ps", "-q", "--filter", "label=tqa.instance=" + instance, "--filter", "label=tqa.conversation"]
    ids = plan.system.run(*search).split()
    if ids:
        tasks = json.loads(plan.system.run("docker", "container", "inspect", *ids))
        require(len(tasks) == len(ids), "Check the task sandboxes.")
        for short, item in zip(ids, tasks):
            labels = item["Config"]["Labels"]
            require(item["Id"].startswith(short) and labels["tqa.instance"] == instance and labels["tqa.conversation"],
                    "The task sandboxes changed. Check their labels.")
        plan.journal.intent("end-tasks", ids=[item["Id"] for item in tasks])
        plan.system.run("docker", "stop", *(item["Id"] for item in tasks))
        require(not plan.system.run(*search), "Wait for this installation's sandboxes to stop.")
    plan.journal.done("end-tasks")


def move_logs(plan, attempt):
    saved = attempt["state"]
    entries = storage(plan)
    if "runtime-state" in entries:
        require(saved not in entries, "The saved log directory already exists.")
        plan.journal.intent("move-logs", directory=saved)
        plan.system.run(*helper(plan), "mv", STATE, "/install/storage/" + saved)
        entries = storage(plan)
        require(saved in entries and "runtime-state" not in entries, "Check the saved logs.")
    plan.journal.done("move-logs")


def restore_files(plan):
    journal = plan.journal
    for name in backup.FILES:
        path = plan.folder / name
        saved = journal.finished / name
        meta = journal.data["files"][name]
        original = backup.file_info(path)
        require(all(meta[k] == original[k] for k in ("mode", "uid", "gid")), "Check the installed file owners.")
        if name in ("install.key", "secrets.toml"):
            # The helper can read the container-owned original. Avoid changing it when it is already identical.
            helper_hash = plan.system.run(*helper(plan, readonly=True), "sha256sum", "/install/" + name).split()[0]
            require(helper_hash == meta["sha256"], "A container-owned key changed. Check the installation.")
            continue
        content = saved.read_bytes()
        if name == "gateway.toml":
            section = re.search(rb"(?ms)^\s*\[workspaces\][^\n]*\n(.*?)(?=^\s*\[|\Z)", content)
            if section:
                body, count = re.subn(rb"(?m)^([ \t]*retention_days[ \t]*=[ \t]*)[0-9]+", rb"\g<1>0", section[1])
                if count:
                    content = content[:section.start(1)] + body + content[section.end(1):]
                    print("Use every needed workspace before restoring its retention_days setting.")
        if path.read_bytes() != content:
            journal.intent("restore-file", name=name)
            os.replace(backup.stage(path, content), path)
            backup.sync_dir(plan.folder)
            journal.done("restored-" + name)


def retained(plan, attempt):
    found = databases(plan)
    for key, oid in (("prior", "original"), ("fresh", "restored")):
        name = attempt[key]
        if name in found:
            if not plan.journal.closed:
                plan.retained.append("Keep database " + name)
            elif found[name] == attempt[oid] and found[name] != found["gateway"]:
                plan.retained.append(command(*plan.postgres, "dropdb", "-U", "tqa", name))
            else:
                plan.retained.append("Check the database identity before cleaning up " + name)
    if attempt["state"] in storage(plan):
        saved = "/install/storage/" + attempt["state"]
        plan.retained.append(command(*helper(plan), "rm", "-r", "--", saved) if plan.journal.closed
                             else "Keep runtime state in " + saved)


def earlier_release(plan):
    restore_files(plan)
    images.restore_tags(plan.system, plan.journal)
    plan.start(old=True)
    plan.journal.finish("returned")
    print("The earlier release", plan.current, "is running and verified.")


def go_back(plan, resume=False):
    verify(plan)
    journal = plan.journal
    attempt = journal.attempt if resume else reserve(plan)
    try:
        plan.stop()
        plan.postgres_image(returning=True)
        if not resume:
            restore_database(plan, attempt)
        swap(plan, attempt)
        if "move-logs" not in journal.data["steps"]:
            end_tasks(plan)
            move_logs(plan, attempt)
        earlier_release(plan)
        return 4
    finally:
        retained(plan, attempt)


def private_json(path):
    meta = backup.file_info(path)
    require(meta["mode"] == 0o600 and meta["uid"] == os.geteuid(), "Check the recovery journal permissions.")
    return json.loads(path.read_bytes())


def interrupted(folder):
    message = "Resolve the unfinished upgrade recorded in .tqa-upgrade.json first."
    try:
        record = private_json(folder / backup.LOCATOR)
        require(record["operation"] == "return" and isinstance(record["attempt"]["complete"], bool), message)
        run = record["run_id"]
        require(re.fullmatch(r"[0-9]{8}T[0-9]{6}Z-[0-9a-f]{12}", run), message)
        finished = Path(record["finished"])
        require(finished.is_absolute() and finished.name == run and finished.resolve() == finished
                and record["partial"] == str(finished) + ".partial" and record["journal"] == str(finished / "backup.json"),
                message)
        meta = finished.stat()
        require(stat.S_ISDIR(meta.st_mode) and meta.st_uid == os.geteuid() and stat.S_IMODE(meta.st_mode) == 0o700, message)
        data = private_json(finished / "backup.json")
        require(data["run_id"] == run and data["format"] == 1 and data["installation"]["folder"] == str(folder), message)
        suffix = run.lower().replace("-", "_")
        attempt = record["attempt"]
        require(attempt["fresh"] == "gateway_restore_" + suffix and attempt["prior"] == "gateway_before_" + suffix and
                attempt["state"] == "runtime-state-before-" + suffix, message)
        journal = backup.Journal.__new__(backup.Journal)
        journal.compensating = False
        journal.folder, journal.locator, journal.id = folder, folder / backup.LOCATOR, run
        journal.partial, journal.finished, journal.directory = Path(record["partial"]), finished, finished
        journal.data, journal.attempt = data, attempt
    except FAILED:
        require(False, message)
    require(attempt["complete"], manual_return(attempt))
    return journal


def resume(system, folder, args, journal):
    data = journal.data
    plan = Plan.__new__(Plan)
    plan.journal, plan.system, plan.folder = journal, system, folder
    plan.parent, plan.args, plan.retained = journal.finished.parent, args, []
    plan.current, plan.target = data["from"], data["to"]
    plan.project = data["installation"]["project"]
    env, _, _ = look.config(system, folder)
    plan.port = int(env.get("TQA_HTTP_PORT", 8080))
    require(plan.project == env.get("COMPOSE_PROJECT_NAME", "tqa") and plan.port == journal.attempt["port"],
            "Check the project and port of the interrupted return.")
    saved_compose(plan)
    print("The return to", plan.current, "was interrupted. Go on with the return or go back to the saved state.")
    require(args.yes or system.ask("Go on with the verified return?"), "Keep the copies and retry to finish the return.")
    with system.engine_lock():
        try:
            result = go_back(plan, resume=True)
        except FAILED:
            plan.state()
            print("The return is incomplete. Next:", command("deploy/upgrade.sh", "--install-dir", folder,
                                                             "--backup-dir", plan.parent))
            result = 3
        report(plan)
        return result
