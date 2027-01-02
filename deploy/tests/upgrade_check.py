"""INST-I-010, 013 and 016: an installation of one release upgraded to this checkout, on a dedicated engine.

`--from` is the earlier release, whose tag this repository has; `--to` is the version this checkout's commit stands for.
The images of both are already on the engine: TQA_*_IMAGE the earlier ones, TQA_NEW_*_IMAGE the new ones.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import re
import secrets
import shutil
import subprocess
import time

import install_check as fixture
from install_check import require, run

VERSION = re.compile(r"[0-9]+\.[0-9]+\.[0-9]+")
TASKS = "/api/v1/conversations"
LIMITS = "/api/v1/admin/limits"
MARKER = "The first workspace survived."


def api(session, path, body=None, method=None):
    status, reply = session.call(method or ("GET" if body is None else "POST"), path, body)
    require(200 <= status < 300, f"API request failed with status {status}")
    return reply


def events(session, path):
    return [item["event"] for item in api(session, path + "/events?after=0&limit=1000")["items"]]


def completed(session, path, previous):
    end = time.monotonic() + fixture.TASK_SECONDS
    while time.monotonic() < end:
        stored = events(session, path)
        require(not any(e["type"] in ("run.failed", "run.cancelled") for e in stored), "task failed")
        if sum(e["type"] == "run.completed" for e in stored) > previous:
            require(any(e["type"] == "text.delta" and e.get("text") for e in stored), "no answer")
            return
        time.sleep(1)
    raise AssertionError("task timed out")


def task(session, title):
    path = TASKS + "/" + api(session, TASKS, {"title": title, "model_route": "local"})["id"]
    api(session, path + "/messages", {"text": title})
    completed(session, path, 0)
    return path


def browser_turn(check, session, path, stage):
    from playwright.sync_api import sync_playwright
    count = sum(e["type"] == "run.completed" for e in events(session, path))
    with sync_playwright() as playwright:
        browser = playwright.chromium.launch(executable_path=os.environ.get("TQA_TEST_CHROMIUM"))
        page = browser.new_page(viewport={"width": 1360, "height": 880})
        page.goto(session.origin + "/login")
        page.get_by_label("Email", exact=True).fill(fixture.EMAIL)
        page.get_by_label("Password", exact=True).fill(check.password)
        page.get_by_role("button", name="Sign in", exact=True).click()
        page.wait_for_url(session.origin + "/")
        page.goto(session.origin + "/c/" + path.split("/")[-1])
        page.get_by_role("article", name="Your message").first.wait_for()
        text = "Check the workspace " + stage + " the upgrade."
        page.get_by_label("Message", exact=True).fill(text)
        page.get_by_role("button", name="Send", exact=True).click()
        completed(session, path, count)
        page.get_by_role("article", name="Your message").filter(has_text=text).last.wait_for()
        page.get_by_role("button", name="Collapse sidebar", exact=True).click()
        page.get_by_role("button", name="Expand sidebar", exact=True).wait_for()
        page.mouse.move(700, 20)
        require(not page.get_by_text(fixture.EMAIL, exact=True).first.is_visible(), "account email in the picture")
        picture = page.screenshot(path=check.output / (stage + ".png"), animations="disabled")
        require(len(picture) <= 200_000, "documentation image exceeds 200 KB")
        browser.close()


def container(*labels):
    command = ["docker", "ps", "-q"]
    for label in labels:
        command.extend(["--filter", "label=" + label])
    ids = run(command).stdout.split()
    require(len(ids) == 1, "expected one matching container")
    return ids[0]


def secret_state(check):
    pg = container("com.docker.compose.project=" + check.name, "com.docker.compose.service=postgres")
    sql = "SELECT encode(nonce||ciphertext,'hex') FROM secrets WHERE ref='secrets/provider'"
    material = run(["docker", "exec", pg, "psql", "-XAt", "-U", "tqa", "-d", "gateway", "-c", sql]).stdout.strip()
    require(len(material) > 80, "missing provider key")
    return hashlib.sha256(material.encode()).digest()


def seed(check, session, pictures):
    paths = [task(session, title) for title in ("Inspect the workspace", "Review the project")]
    sandbox = container("tqa.conversation=" + paths[0].split("/")[-1])
    run(["docker", "exec", sandbox, "sh", "-c", "printf '%s' '" + MARKER + "' > /workspace/upgrade-marker.txt"])
    api(session, "/api/v1/admin/secrets/provider", {"value": secrets.token_hex(24)}, "PUT")
    limits = {row["key"]: row for row in api(session, LIMITS)["items"]}
    key = "admission.per_user"
    row = limits[key]
    value = 1 if row["value"] != 1 else 2
    api(session, LIMITS + "/" + key, {"value": value, "version": row["version"]}, "PUT")
    if pictures:
        browser_turn(check, session, paths[0], "before")
    return {path: events(session, path) for path in paths}, secret_state(check), key, value


def verify(check, session, saved, pictures):
    tasks, credential, key, value = saved
    require(api(session, "/api/v1/auth/me")["role"] == "admin", "old session lost")
    ready = api(session, "/readyz?detail=1")
    require(ready["ready"] and ready["checks"] and all(ready["checks"].values()), "readiness failed")
    require(credential == secret_state(check), "stored provider credential changed")
    limits = {row["key"]: row for row in api(session, LIMITS)["items"]}
    require(limits[key]["value"] == value, "setting lost")
    for path, earlier in tasks.items():
        require(events(session, path)[:len(earlier)] == earlier, "task history changed")
    first = next(iter(tasks))
    require(api(session, first + "/files/content?path=upgrade-marker.txt")["text"] == MARKER, "workspace lost")
    if pictures:
        browser_turn(check, session, first, "after")
    else:
        api(session, first + "/messages", {"text": "Inspect the workspace again"})
        completed(session, first, 1)
    task(session, "Start a new project")


def publish(check, registry, new, fail):
    for role, variable in fixture.IMAGES.items():
        reference = f"{registry}/tensorquay-agent-{role}:{new}"
        source = os.environ["TQA_NEW_" + variable[4:]]
        if role == "gateway" and fail:
            # The normal entrypoint accepts "check". Only the default start command uses a missing file.
            cid = run(["docker", "create", "--network", "none", source]).stdout.strip()
            try:
                run(["docker", "commit", "--change", 'CMD ["/missing-gateway.toml"]', cid, reference])
            finally:
                run(["docker", "rm", "-v", cid])
        else:
            run(["docker", "tag", source, reference])
        run(["docker", "push", "--quiet", reference], timeout=900)
        run(["docker", "image", "rm", reference])


def dump_on_full_disk(check, env):
    """Send the actual dump to the kernel's always-full device. Leave every other Docker command alone."""
    require(Path("/dev/full").is_char_device(), "INST-I-016 needs the full device")
    shim = check.scratch / "docker"
    env["REAL_DOCKER"] = shutil.which("docker")
    env["DUMP_SEEN"] = str(check.scratch / "dump-attempt")
    shim.write_text("""#!/bin/sh
for arg do
    if [ "$arg" = pg_dump ]; then
        : > "$DUMP_SEEN"
        exec "$REAL_DOCKER" "$@" > /dev/full
    fi
done
exec "$REAL_DOCKER" "$@"
""")
    shim.chmod(0o700)
    env["PATH"] = str(check.scratch) + os.pathsep + env["PATH"]


def check_image(service, actual, expected):
    # A registry round trip can change the local ID with Docker's containerd image store.
    def layers(reference):
        result = run(["docker", "image", "inspect", "--format", "{{json .RootFS.Layers}}", reference])
        values = json.loads(result.stdout)
        require(isinstance(values, list) and values and all(isinstance(v, str) and v for v in values),
                service + " image layers unavailable")
        return values

    require(layers(actual) == layers(expected), service + " image layers mismatch")


def exercise(check, case, old, new):
    check.version = old
    try:
        registry = check.mirror()
    except fixture.shell.CommandFailed as error:
        fixture.shell.command_failure(error.cmd, check.env, error, extra=check.secret_values())
        raise
    run(["git", "clone", "--shared", "--quiet", "-b", "v" + old, str(fixture.ROOT), str(check.clone)])
    port = fixture.free_port()
    status, _ = check.installer(registry, port, fixture.free_pool(check.env))
    require(status == 0, "installation failed")
    session = fixture.Session(f"http://localhost:{port}")
    api(session, "/api/v1/auth/login", {"email": fixture.EMAIL, "password": check.password})
    check.say("Signed in to the earlier release")
    candidate = check.scratch / "candidate"
    run(["git", "clone", "--quiet", "--no-tags", str(fixture.ROOT), str(candidate)])
    for version, rev in ((old, "v" + old), (new, "HEAD")):
        sha = run(["git", "rev-parse", rev + "^{commit}"], cwd=fixture.ROOT).stdout.strip()
        run(["git", "tag", "v" + version, sha], cwd=candidate)
    publish(check, registry, new, case == "013")
    saved = seed(check, session, case == "010")
    check.say("Two tasks, workspace file, provider credential and changed setting verified before upgrade")
    backup = check.scratch / "backups"
    backup.mkdir()
    env = dict(check.env, TQA_IMAGE_REGISTRY=registry)
    if case == "016":
        dump_on_full_disk(check, env)
    args = ["deploy/upgrade.sh", "--install-dir", str(check.install_dir), "--backup-dir", str(backup), "--yes"]
    result = subprocess.run(args, cwd=candidate, env=env,
                            text=True, capture_output=True, timeout=2400)
    output = result.stdout + result.stderr
    check.printed.append(output)
    require(not check.secrets_printed()[0], "sensitive output")
    check.say("INST-I-" + case + " upgrade exit " + str(result.returncode))
    (check.output / "upgrade.log").write_text(output)
    if case == "010":
        require(result.returncode == 0 and "Upgraded" in output, "upgrade did not succeed")
    elif case == "013":
        require(result.returncode == 4 and "Upgraded" not in output, "failed start did not return to the earlier release")
    else:
        require(Path(env["DUMP_SEEN"]).exists(), "dump did not reach the full device")
        require(result.returncode == 3 and "Your installation runs as before" in output, "no safe return on disk full")
        require(all(p.name.endswith(".partial") for p in backup.iterdir()), "published a failed backup")
    running = new if case == "010" else old
    for service in ("gateway", "web"):
        cid = container("com.docker.compose.project=" + check.name, "com.docker.compose.service=" + service)
        key = ("TQA_NEW_" if running == new else "TQA_") + service.upper() + "_IMAGE"
        actual = run(["docker", "inspect", "--format", "{{.Image}}", cid]).stdout.strip()
        check_image(service, actual, os.environ[key])
    if case == "010":
        settled(check, args, candidate, env, new)
    verify(check, session, saved, case == "010")
    check.say("History, existing login, file, setting, credential, old and new turns and readiness verified")


def settled(check, args, candidate, env, new):
    """No container keeps the installer's first-start.yml in its label, and the same command again changes nothing."""
    listed = ["docker", "ps", "-aq", "--no-trunc", "--filter", "label=com.docker.compose.project=" + check.name]
    form = '{{.Name}} {{index .Config.Labels "com.docker.compose.project.config_files"}}'
    before = run(listed).stdout.split()
    files = run(["docker", "inspect", "--format", form, *before]).stdout
    require(len(before) >= 3 and "docker.yml" in files and "first-start.yml" not in files, "a label names first-start.yml")
    again = subprocess.run(args, cwd=candidate, env=env, text=True, capture_output=True, timeout=600)
    output = again.stdout + again.stderr
    check.printed.append(output)
    require(not check.secrets_printed()[0], "sensitive output")
    (check.output / "second-run.log").write_text(output)
    require(again.returncode == 0 and "Already on " + new in output, "the second run didn't say it is done")
    require(sorted(run(listed).stdout.split()) == sorted(before), "the second run changed a container")
    check.say("No label names first-start.yml; a second run says Already on " + new + " and changes no container")


def clean_scratch(check):
    """Some rootless engines map container root to a different account from the test runner."""
    if not check.scratch.exists():
        return
    require(check.install_dir.parent == check.scratch and not check.install_dir.is_symlink(), "unexpected test folder")
    helper = ["docker", "run", "--rm", "--network", "none", "--user", "0:0", "--mount",
              f"type=bind,source={check.scratch},target=/test", fixture.TOYBOX]
    owner = run([*helper, "stat", "-c", "%u:%g", "/test"]).stdout.strip()
    require(re.fullmatch("[0-9]+:[0-9]+", owner), "unknown test folder owner")
    if check.install_dir.exists():
        run([*helper, "chown", "-R", owner, "/test/" + check.install_dir.name])
    shutil.rmtree(check.scratch)


def version(text):
    """A release's number without its v, as the images' tags have it."""
    if not VERSION.fullmatch(text):
        raise argparse.ArgumentTypeError(f"{text!r} is not a version such as 18.6.4")
    return text


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--case", choices=["010", "013", "016"], required=True)
    parser.add_argument("--from", dest="old", required=True, type=version, help="the earlier release, such as 18.6.4")
    parser.add_argument("--to", dest="new", required=True, type=version, help="the version of this checkout's commit")
    args = parser.parse_args()
    require(args.old != args.new, "--from and --to are the same version")
    require(os.environ.get("TQA_DOCKER_TESTS") == "1", "Docker tests require TQA_DOCKER_TESTS=1")
    require(not run(["docker", "ps", "-aq", "--filter", "label=com.docker.compose.service=gateway"]).stdout.strip(),
            "use a dedicated engine without an installation")
    for variable in fixture.IMAGES.values():
        for key in (variable, "TQA_NEW_" + variable[4:]):
            require(fixture.image_id(os.environ[key]), "missing image for " + key)
    args.output.mkdir(parents=True, exist_ok=False, mode=0o700)
    check = fixture.Check(args.output.resolve(), os.environ.copy())
    check.install_dir = check.scratch / "test équipe"
    check.save_tags()
    try:
        exercise(check, args.case, args.old, args.new)
    finally:
        directories = (check.scratch / "backups").glob("*")
        prefixes = ["tqa-upgrade-" + p.name.split(".")[0].lower() + ":" for p in directories
                    if re.fullmatch(r"[0-9]{8}T[0-9]{6}Z-[a-f0-9]{12}(?:\.partial)?", p.name)]
        tags = run(["docker", "image", "ls", "--format", "{{.Repository}}:{{.Tag}}"]).stdout.split()
        for tag in tags:
            if tag.startswith(tuple(prefixes)):
                run(["docker", "image", "rm", "--no-prune", tag], check=False)
        # Put back only aliases. The caller also owns the target release images.
        for tag, prior in check.saved.items():
            if prior and fixture.image_id(tag) != prior:
                run(["docker", "tag", prior, tag], check=False)
        restored, _ = check.teardown()
        clean_scratch(check)
        check.say("Shared image tags restored: " + str(restored))
        require(restored, "engine tags not restored")
        require(not check.scratch.exists(), "the test installation was not removed")


if __name__ == "__main__":
    main()
