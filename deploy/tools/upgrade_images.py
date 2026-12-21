"""Protect shared image names across a pull and compensate only observed changes."""
import os
import re

from upgrade_look import image, require
from upgrade_start import revision


def minimum(system, version):
    path = f"refs/tags/v{version}:crates/tqa-types/src/limits.rs"
    text = system.run("git", "show", path)
    limits = re.findall(r"(?m)^pub const MIN_RUNTIME_REVISION: u16 = ([0-9]+);", text)
    require(len(limits) == 1, "Check the release's minimum runtime revision.")
    return revision(limits[0], 1)


def describe(record, floor=None):
    entry = dict(id=record["Id"], digest=next(iter(record.get("RepoDigests") or []), None))
    if floor:
        labels = record["Config"].get("Labels") or {}
        entry["revision"] = revision(labels.get("org.tensorquay.protocol-revision"), floor)
        require(labels.get("org.tensorquay.environment") == "minimal", "Check the Minimal environment image.")
    return entry


def tag_id(system, tag):
    ids = set(system.run("docker", "image", "ls", "--no-trunc", "-q", "--filter", "reference=" + tag).split())
    require(len(ids) <= 1, "Check ambiguous image tags before retrying.")
    return next(iter(ids), None)


def inventory(system, facts, current, target, options):
    registry = os.environ.get("TQA_IMAGE_REGISTRY") or "ghcr.io/tensorquay"
    require(re.fullmatch(r"[a-z0-9][a-z0-9._:/-]*", registry), "Check TQA_IMAGE_REGISTRY.")
    floor = minimum(system, current)
    old = {}
    for role in ("gateway", "web"):
        old[role] = describe(image(system, facts["env"][f"TQA_{role.upper()}_IMAGE"], role,
                                   facts["services"][role]["Image"]))
    old["runtime"] = describe(image(system, facts["runtime"], "runtime"), floor)
    old["minimal"] = old["runtime"]
    for role, ref in facts["environments"].items():
        old[role] = describe(image(system, ref, role))
    for cid in facts["models"]:
        ident = system.run("docker", "inspect", "--format", "{{.Image}}", cid)
        old["fake-model"] = describe(image(system, ident, "fake-model"))
    aliases = {"tqa-runtime:base": "runtime", "tqa-runtime:minimal": "runtime"}
    roles = ["runtime", "gateway", "web"]
    for flag in options:
        role = flag[2:]
        roles.append(role)
        aliases["tqa-fake-model:local" if role == "fake-model" else "tqa-runtime:" + role] = role
    release = {f"{registry}/tensorquay-agent-{role}:{target}": role for role in roles}
    tags = {}
    for name, role in {**release, **aliases}.items():
        before = tag_id(system, name)
        digest = describe(image(system, before, role))["digest"] if before else None
        tags[name] = dict(before=before, digest=digest, expected=None, role=role, release=name in release)
    return dict(old=old, target=None, minimum=floor, target_minimum=minimum(system, target)), dict(names=tags, holds={})


def hold(system, journal, ids):
    holds = journal.data["tags"]["holds"]
    for uid in sorted(set(ids) - set(holds.values())):
        tag = f"tqa-upgrade-{journal.id.lower()}:image-{len(holds)}"
        require(not tag_id(system, tag), "A holding tag already exists. Check the engine.")
        journal.intent("hold", tag=tag, image=uid)
        system.run("docker", "image", "tag", uid, tag)
        require(tag_id(system, tag) == uid, "A holding tag changed. Check the engine.")
        holds[tag] = uid
        journal.done("hold")


def protect(system, journal):
    data = journal.data
    ids = [item["id"] for item in data["images"]["old"].values()] + [data["postgres"]["image_id"]]
    ids.extend(item["before"] for item in data["tags"]["names"].values() if item["before"])
    hold(system, journal, ids)


def observe(system, journal):
    """A failed pull can have moved several tags without printing any exports."""
    names = journal.data["tags"]["names"]
    for name, tag in names.items():
        if tag["release"]:
            tag["expected"] = tag_id(system, name)
    by_role = {tag["role"]: tag["expected"] for tag in names.values() if tag["release"]}
    for tag in names.values():
        if not tag["release"]:
            tag["expected"] = by_role[tag["role"]]
    journal.save()


def pull(system, journal, options):
    journal.intent("pull")
    try:
        output = system.run("deploy/pull-images.sh", *options, timeout=3600)
    finally:
        observe(system, journal)
    values = {}
    for line in output.splitlines():
        if line.startswith("export "):
            match = re.fullmatch(r"export (TQA_(?:RUNTIME|GATEWAY|WEB)_IMAGE)='([a-zA-Z0-9._/@:-]+)'", line)
            require(match and match[1] not in values, "Check pull-images.sh output.")
            values[match[1]] = match[2]
    require(len(values) == 3, "Missing image assignments. Check pull-images.sh.")
    images = journal.data["images"]
    target = {}
    for name, tag in journal.data["tags"]["names"].items():
        role, uid = tag["role"], tag["expected"]
        require(uid and tag_id(system, name) == uid, "A release tag changed. Check the engine.")
        if not tag["release"]:
            continue
        ref = values.get(f"TQA_{role.upper()}_IMAGE", name)
        if role == "runtime":
            require(ref == uid, "The runtime ID changed.")
        if role in ("gateway", "web"):
            require(re.fullmatch(re.escape(name.rsplit(":", 1)[0]) + r"@sha256:[a-f0-9]{64}", ref),
                    "Use the exact gateway and web digests from the registry.")
        item = image(system, ref, role, uid)
        target[role] = describe(item, images["target_minimum"] if role == "runtime" else None)
        if role in ("gateway", "web"):
            require(ref in item["RepoDigests"], "Check the digest of the pulled image.")
            target[role]["digest"] = ref
    target["minimal"] = target["runtime"]
    images["target"] = target
    journal.done("pull")
    return values


def restore_tags(system, journal):
    tags = journal.data["tags"]
    moved = {}
    for name, item in tags["names"].items():
        actual = tag_id(system, name)
        if actual == item["before"]:
            continue
        require(actual and actual == item["expected"], "A shared image tag changed unexpectedly.")
        moved[name] = actual
    hold(system, journal, moved.values())
    for name, uid in moved.items():
        before = tags["names"][name]["before"]
        journal.intent("return-tag", tag=name, image=before)
        require(tag_id(system, name) == uid, "An image tag changed during recovery.")
        if before:
            system.run("docker", "image", "tag", before, name)
        else:
            require(any(saved == uid and tag_id(system, tag) == uid for tag, saved in tags["holds"].items()),
                    "Keep a holding tag before detaching a new alias.")
            system.run("docker", "image", "rm", "--no-prune", name)
        require(tag_id(system, name) == before, "Check the restored tag.")
        journal.done("return-tag")
