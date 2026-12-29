# ADR-0046: Upgrade a single installation with one command

## Status

Accepted

## Date

2026-12-19

## Context

An operator can install with one command. To upgrade, they must match a checkout to a running release, recover
the options used to install it, move host-wide image tags and edit two files together. The first start can migrate
the database. Starting the old binary against that database can fail even if both edits were undone.

We want a short pause, a backup we have actually read and a way back even after the checkout has changed.
[Issue #284](https://github.com/TensorQuay/tensorquay-agent/issues/284) specifies the safety rules. Follow
`deploy/README.md` at **v18.5.1**, “Upgrading to a new release” and “To go back”. The guide checks both image references,
reads the custom dump back before proceeding and moves the tasks’ logs aside on return. As the [maintainer explains](https://github.com/TensorQuay/tensorquay-agent/issues/284#issuecomment-7878231797),
the manual procedure replaces the database with `dropdb` and `createdb`. R5 deliberately keeps the current
database until a fresh one has restored successfully, then retains it under another name. A failed restore
must leave the operator a working copy.

## Decision

### One entry point, one installation

`deploy/upgrade.sh` checks Python 3 (the installer's minimum), Docker Engine 27.4.0 or newer and Compose 2.31.0
or newer. Set `umask 077` on Linux and macOS. `--help` needs no engine. Keep the wrapper thin. Put the sequence in
`deploy/tools/upgrade.py` and separate discovery, backup, changes, restore and user messages by job. Use the
standard library and `shell.py`'s `Refused`, `StepFailed` and `redact`. Leave `install.py` alone. Discovery reuses `default_install_dir` and
the installer’s command runner with its own environment policy.

Since 21 Dec 2026 [the command](../../deploy/upgrade.sh) upgrades and goes back; the read-only checks and the preview
came first. The install guide doesn't name it until all of its trials on real installations (INST-I-010 to INST-I-017)
have passed.

- `deploy/upgrade.sh [--install-dir DIR] --check` inspects and reports. With no mode, upgrade to the release at HEAD.
  `--dry-run` prints all the planned steps, including conditional recovery, without executing a changing step.
  Neither read-only mode creates files, pulls images, starts containers or stops services.
- `deploy/upgrade.sh [--install-dir DIR] --back BACKUP` restores one completed snapshot. It needs neither a
  release checkout for the old version nor a working gateway. `--yes` confirms ordinary questions. Without it,
  refuse before changing anything if the first question has no terminal. An unattended process never waits for input.
- Pass argument vectors through one `system` object, including Git, the image script, the helper and every Docker
  call. Never evaluate shell output. Remove all `COMPOSE_*` and `TQA_*` variables from each child environment
  except `TQA_DOCKER_SOCKET`, `TQA_DOCKER_GID` and `TQA_IMAGE_REGISTRY`. Keep paths as single arguments.
  Route files, prompts, HTTP, time and free space through that object too, so tests can reject every unknown call.

### Find and check before writing (R1)

1. Resolve the installer's default directory or `--install-dir`. Take a non-blocking advisory lock on the open
   directory for the run. A competing run exits 2. Check for an interrupted operation before requiring healthy
   services or matching live files. A reader can report that operation without advancing it.
2. Inspect containers by the labels `com.docker.compose.project`, `com.docker.compose.project.environment_file`,
   `com.docker.compose.project.config_files` and `com.docker.compose.service`. Match the one absolute
   `compose.env`, its configured folder, the gateway's actual binds and the project's services. Reject missing,
   ambiguous or crossed ownership, including multiple env files. Check the file count before resolving paths.
   Compare both sides of each folder, env file and bind path after resolving symlinks. Never guess names. Find the project's network
   with `com.docker.compose.network=sandboxes` and read its `tqa.instance`. Count running containers with that
   value and a task's `tqa.conversation` label. Ignore helpers. Refuse ambiguous network ownership.
3. Every Compose invocation passes `-p PROJECT --env-file ABSOLUTE_ENV` and one `-f` per file in order, even for
   `exec`, `stop` and retries. Use the identified current files for the running stack, the target release file
   for the new start and the saved file for recovery. A checkout path can now hold different bytes. Use the
   release copy below for old-stack operations that depend on its contents. Verify the service IDs before stopping.
   If the original path disappeared, discovery can still inspect the labelled containers directly.
4. For a forward upgrade, compare the container `.Image` IDs of gateway and web with the IDs obtained by
   resolving both `compose.env` references locally.
   Refuse any mismatch. Read the unique release in the running gateway image's `RepoTags` for its repository.
   For an image ID with no repository, use the distinct release versions across all its tags.
   If absent or ambiguous, require `--from VERSION`. A supplied version must match any available evidence. Compare numeric
   major, minor and patch components with the exact release tag at HEAD. Refuse an untagged or modified release,
   a downgrade (point to `--back`) or conflicting evidence. Equal gives “Already on …” and 0 without pulling.
   Minor and patch releases upgrade in place. On a major change quote that release's **Upgrade notes** and
   require `--accept-upgrade-notes` even with `--yes`. If the relevant notes cannot be identified, direct
   the operator to the guide and stop.
5. Recognise Minimal from the configured runtime, Workstation and Desktop from registered images and their
   built-in labels, and the test model from its route and the image attached to this project's control network.
   A shared tag alone proves nothing about this install. Count edited Workstation and Desktop
   when choosing which bases to pull by default. This makes the new bases available for rebuilding. Report
   each edited environment by name even when its base is excluded. It keeps its own image.
   Apply `--workstation`, `--no-workstation`, `--desktop`
   and `--fake-model` before reporting the plan. Desktop includes Workstation. Reject conflicting flags.
   Pass only the positive selections to `deploy/pull-images.sh`. Pulling the test model updates its alias.
   Its separate running container keeps its image until recreated. Say so. Name other projects on the engine and warn
   that the shared `tqa-runtime:*` tags can change their environments at their next start. Never restart them.
6. Until slice 5, refuse local builds (`:local`), manual `[runtime.builtin_images]` pins, multiple Compose files
   and microVMs. Distinguish the release script's own test-model alias and runtime ID from local builds.
   Point to the applicable image, configuration, multiple-installation or microVM steps in the deployment guide.
7. Report folder, project, actual address and port, both releases, environments, test model, running task sandbox
   count, database bytes and both free-space figures. Get `pg_database_size` through this project's Postgres
   service, available space on its data volume there, and space at the backup parent on the host. Require
   `ceil(1.1 × database bytes)` at each destination, adding the reservations on a shared filesystem. Recheck
   before use. Refuse an active workspace copy (`workspaces.state = 'forking'`) and check again after the stop.
   Show decimal MB or GB and the required amount on refusal. Compare exact bytes and round requirements up
   for display. Flush each report line so a piped refusal follows the report.
   Describe the pause and the tasks at risk before asking to proceed.

### Which Compose file goes into the backup? (Question 1)

Read `git show v<running-version>:deploy/compose/docker.yml` from the exact verified local release tag, including
when `--from` supplied the version. Check the tag exists in `refs/tags` and resolves to that release. Capture the
blob unchanged. Refuse before pulling if the file is unavailable. Tell the operator to fetch the missing release
tag and retry. A label records a filename, which may now point at the new release. In a trial from the v18.5.0
checkout, the v18.4.2 blob matched the file used to install v18.4.2 byte for byte.

### One writer per engine (R1, R4)

Different installations share image tags. For an upgrade, a return or a resumed write, take the installation
lock first, then an exclusive non-blocking `flock` on `/var/tmp/tqa-upgrade-<engine-id>.lock` on the local
host. Use the validated Docker daemon ID from `docker info`. Socket aliases and different home directories
must lead to the same file. Take both locks before creating a journal, pulling or moving tags. Recheck the
observed IDs under lock and hold both descriptors through verification and any recovery. Close them on exit.
After taking the lock, refresh the file’s timestamp to discourage age-based cleanup and refuse if the open
file and its path no longer have the same device and inode.
Never unlink the lock file or steal a lock after a timeout. A process exit releases the lock.

If absent, create the empty file exclusively with mode 0600. Only its owner may reopen it. For a shared
engine an administrator can provision it in advance, owned by root with mode 0660 and a group limited
to the engine's operators. Open without following links and verify a single-link regular file, owner and mode.
If another account holds the lock, access is denied or the file is unsafe, exit 2 before changes. Say whether
to wait and retry or ask the engine operator to check access. Never fall back to a private lock. Read-only
modes create no lock file.

### PostgreSQL compatibility (R1–R3, R5)

The target Compose file also controls `postgres`. Inspect the running container's image ID and read
`SHOW server_version` and `SHOW server_version_num` over its local socket. Compare the running major with
the explicit major in the release's digest-pinned Postgres image reference in `deploy/compose/docker.yml`.
If the earlier release's pin cannot be matched to the running image, refuse and ask the operator to
reconcile them before relying on it for recovery.
If either major is unknown or they differ, refuse before pulling or stopping anything (exit 2), even with
`--yes` or `--accept-upgrade-notes`. Show both versions. A different major cannot use the existing data
directory in place. Ask the operator to plan a separate PostgreSQL migration.

Under both locks, protect the earlier image with a holding tag. While the old stack runs, resolve the target
pin locally or pull it by digest alongside the other images. Verify the image's `PG_MAJOR` against the
server before stopping services. A contradiction after a pull follows the pull failure path. Record both
image IDs. An unchanged ID leaves the container running. For a different ID of the same major, wait until
backup publication and both file edits. Journal the change and recreate only `postgres` on the same volume
with the target Compose file. Use `up -d --no-build --no-deps --force-recreate --wait --wait-timeout SECONDS postgres`.
Verify health, image ID, server version, volume and cluster identifier before starting the application.
Never initialise a replacement volume. Keep the application stopped on a mismatch.

On return, check the saved major against the current server before any changes. After stopping the
application and before restoring the dump, apply the same image rule using the saved Compose file and
earlier ID. If the forward recreation failed, first recover the old Postgres service from the journal
on the verified original volume. If its identity or health cannot be confirmed, keep both application
services down and report the recovery step (exit 3). Never repeat a verified recreation on resume.

### Prepare while the earlier release runs (R2–R3)

1. Identify the exact value spans of `TQA_GATEWAY_IMAGE` and `TQA_WEB_IMAGE` in `compose.env` and `image` in
   `[runtime]` in `gateway.toml`. Require exactly one of each before any change. Reject ambiguous quoting,
   duplicates, unsafe links or unsupported syntax. Preserve unrelated bytes, comments, order, owner and mode.
   Record the original fingerprints and check them again before replacing anything.
2. After confirmation, take the engine lock, reserve a unique private directory and record the operation as
   described below. Record each tag the pull may move, including
   release tags, `tqa-runtime:base`, `:minimal`, selected `:workstation` and `:desktop`, and `tqa-fake-model:local`.
   Save its old image ID and registry digest or its absence. Give each old image a unique holding tag before
   pulling, so moving the last alias cannot lose it. Protect the new images too before undoing any aliases.
3. Run `deploy/pull-images.sh` with the chosen options. Accept only its three expected image assignments,
   validated against local inspection. Keep the gateway and web digest references and the runtime ID. Stage
   the candidate `gateway.toml` beside the original. Use the new gateway image to run `tqa-gateway check`
   with the candidate configuration mounted read-only and networking disabled. A rejected file leaves both
   services up. Check the target runtime revision now and again after the start.
4. Stop only `web` and `gateway`. Keep Postgres up. Confirm the stop, the workspace check and the available
   space. Dump `gateway` with `pg_dump -U tqa -d gateway --format=custom` over `exec -T`. Copy the five
   original files and the old Compose blob. For `install.key` and `secrets.toml`, run the guide's digest-pinned
   Toybox helper without networking, with the source mounted read-only, streaming each copy into a private file.
5. Require the dump writer to succeed. Feed the entire saved stream to `pg_restore --file=/dev/null` and require
   success. Check every payload's length and SHA-256, then publish the backup. Tell the operator where it is.
   **The backup does not contain the workspaces' files.**
6. Only now stage the two env values in a private sibling of `compose.env`. Preserve ownership and permissions
   on both candidate files. Sync each, rename it over its original and sync its directory. Record each
   rename separately. No start may see half of the pair. Apply the Postgres image decision above.

### A discoverable, verified backup (R2, R4)

Use `--backup-dir DIR` or a directory under the home folder as the parent. Resolve it and reject locations
inside any Git checkout, including worktrees and symlink aliases. Create an exclusive `<UTC>-<run-id>.partial`
directory (0700), with regular files (0600) regardless of the caller's umask. Require the parent and destination
to be on the same filesystem. Never reuse a name. The finished name omits `.partial`.

`backup.json` is a versioned JSON object. Only the following typed fields are admitted. Times are UTC with a
zone, sizes are integer bytes, IDs are opaque strings, and hashes are 64 lowercase hexadecimal digits.

| Field | Contents |
|---|---|
| `format`, `run_id`, `started_at`, `snapshot_at` | Integer 1, a fresh random ID, start time and the time the stopped installation was captured. The last is null until capture. |
| `from`, `to`, `options` | Two release versions and booleans for Workstation, Desktop and the test model. |
| `installation` | Canonical folder, project, sandbox instance, Postgres volume identity and cluster system identifier. Compare these with the engine and `pg_control_system()` on return. |
| `postgres` | Running `image_id`, pinned `digest`, exact `server_version` string and integer `server_version_num` at capture. Record the target digest and resolved ID separately as `target_digest` and `target_image_id` (null until resolved). |
| `images` | Old and target maps by role (gateway, web, runtime, each environment and test model if used). Each entry records image ID, registry digest reference when available, and runtime revision where applicable. A pending target is null. Record each release's minimum accepted revision. Distinguish a running container's ID from the ID behind its tag. |
| `tags` | For each affected tag, its previous ID or null, holding tag and expected replacement ID when known. Include every holding tag and the image ID it protects. |
| `partial_dirs` | Absolute names and run IDs of unfinished captures retained across retries. Carry them into the finished manifest so a later return can list them too. |
| `files` | Map by fixed basename to `size`, `sha256` and original `mode`, `uid`, `gid` for installed files. Completed set is `gateway.dump`, `compose.env`, `gateway.toml`, `models.toml`, `secrets.toml`, `install.key` and `docker.yml`. |
| `verified`, `steps`, `pending` | Boolean read-back result, ordered completed step names and one pending intent or null. An intent gives a step name, expected before/after IDs, hashes or reserved names needed to recognise its effect. |

The manifest excludes its own changing bytes from `files`. Validate the schema, exact payload set, regular file
types, names, ownership and permissions. Reject traversal and links. Hashes detect damage. Only restore a backup
the operator trusts, as someone able to change both the manifest and the payload could replace the Compose file.

Before the first tag change, persist the initial manifest and `<install-dir>/.tqa-upgrade.json` (0600).
This locator records the operation, run ID, absolute partial and finished directory names, any earlier
partial directories and the active journal path. Check owner, mode, paths, run ID and installation identity
before trusting it. Refuse a symlink or an inconsistent locator. This finds even a non-default destination
after a crash. Write each intent **before** its effect and record completion **after** checking the result.
For each update write a private sibling, sync, rename and sync its parent. Sync the payloads and directory
before publishing by a single no-replace rename and syncing the parent. Both `verified` and the finished name
are required for `--back`.
Keep the payloads immutable. Finish the upgrade journal in `backup.json`. A later restore has a separate
private attempt journal with its own ID, locator, steps, pending intent and saved object names, so repeated
restores never overwrite evidence of the first one.

### How long can a start take? (Question 2, R3)

Allow **15 minutes** per application start, including migrations. On upgrade or return,
`--start-timeout SECONDS` sets a longer limit (whole seconds, default 900, minimum 900). Reject invalid
values before changes. Use the same limit for a separate Postgres recreation if needed. Give the application
one monotonic deadline covering Compose and the subsequent checks. Start only the
application services with `up -d --no-build --no-deps --wait --wait-timeout SECONDS web gateway` after
verifying Postgres. Show both releases, elapsed time, limit and service states every 15 seconds. Say the
gateway may be migrating. Bound inspections and HTTP requests by the remaining time.

Compose can return an error early when the gateway is `unhealthy`. Inspect the actual services. If the
expected gateway is alive and health is the only problem, keep polling the same start until the original
deadline. Never restart it or reset the clock. If all checks below pass in time, report success even
after that Compose error. An exited gateway, wrong image or permanent Compose error fails immediately.

At expiry, if the gateway is alive and there is a terminal, ask whether to keep waiting for another
interval of the selected length. Continue observing the same process on consent. With `--yes` the
specified limit is final, including the default when omitted. Never prompt for extra time in that mode
or without a terminal. On refusal or expiry without extension, follow R4, including the check for possible
access before any automatic return.

Require the following together before saying “Upgraded” or confirming a return.

- Both healthy containers belong to this installation and their inspected `.Image` IDs equal the expected
  gateway and web IDs, resolved from the pinned references.
- `GET /readyz` returns 200 directly at the installation's own published port, without a redirect.
- Re-read `[runtime].image`. Its local ID must match the planned runtime. Parse its
  `org.tensorquay.protocol-revision` label by the release's rules. Use `MIN_RUNTIME_REVISION` from the
  tagged `crates/tqa-types/src/limits.rs` (10 in v18.5.0). Accept canonical decimal revisions from the floor
  through 65535. An absent label means revision 1 and fails that floor. Save the old floor for recovery.

Track possible access independently of these checks. Record a successful readiness response immediately,
even if a later check fails. If the service may have accepted work, including an unobserved interval after
a crash, use the explicit restore warning below. A failed final check alone cannot prove nobody used it.

### What happens to a running task? (Question 3)

Ask people to finish work and check **Settings › Status › Before a restart** before the pause. An idle
sandbox can still be running. A container count cannot establish that all work has finished. During a stop
a sandbox can stay alive and a tool can still change files. Open pages reconnect automatically. On reconnect
the gateway supplies the last stored sequence and the runtime resends the missing tail. A broken model request
starts that step again, losing the partial answer and the time spent waiting for it. The v18.5.0 runtime's
default link wait is two minutes. A long pause or loss of the sandbox can leave a run failed
or interrupted. On resume a started tool without a recorded result is marked interrupted. Check its effects
before trying it again. A restart cannot undo work outside the database.

On a real Docker installation of v18.5.0 (`c0b1b6ae`), a Minimal task used the scripted model's held request
in `deploy/tests/fixtures/desktop.json`. After the first `step.started` and receipt of the model request,
we stopped web and gateway and brought both back on the same images. The sandbox ID and signed-in session
survived. The 12 consecutive events included one `message.user`, `provider.retry` with reason `gateway_link`,
a second `step.started` at attempt 2 and `run.completed`. This observed one short restart. A migration can
outlast the retry window.

### Which environments need rebuilding? (Question 4)

Use the operator's existing access to the project's Postgres service. Through `exec -T postgres` use `psql -X`
as `tqa` on the local socket, with a fixed read-only query on `gateway`. Select only active templates' `name`,
`image`, `image_id`, `last_set_by`, `seed_state` and `customised_builtin`. Avoid credential columns and whole
documents. Check the pinned image locally by ID. A moving tag can describe a different image. No web sign-in
or administrator token is needed.

- The implicit Minimal (`last_set_by = 'seed'`, current seed matching `[runtime]`, no explicit templates)
  and unmodified registered built-ins (`last_set_by = 'builtin'`, `customised_builtin` false) follow the
  new images. Verify their IDs after start. Do not infer this from the name.
- List explicit templates from configuration, administrator-defined environments, edited built-ins and
  recipe builds by name. They keep their own images. Rebuild each custom image based on the older runtime
  from the new base, or point the template at a replacement. A missing image, invalid revision or revision
  below the floor requires attention before use. Flag any additional rebuild required by the release notes.
- Distinguish a compatible older image from one with all new capabilities. For example, a revision 16
  environment can run on v18.5.0 but needs rebuilding for revision 17 watchers. If provenance or the query
  is unavailable, report the uncertainty and direct the operator to **Settings › Environments**. Never
  silently change a custom template, launch a build or claim an unknown image is current.

### Go back without discarding the present database (R5)

1. Under both locks, accept only a completed backup of this installation. Match identity independently
   of the supplied file using the project's labelled Postgres service, volume and sandbox network. Verify every
   size and SHA-256, read the entire dump again and check space. Resolve
   every earlier image by ID. If missing, retrieve by recorded registry digest and verify the exact ID
   before touching the installation. If any cannot be recovered, refuse. A registry fetch may populate
   the image cache. Never guess a tag. Use the saved `docker.yml` for this restore.
2. Show the snapshot time and ask before stopping anything. `--yes` answers this explicit `--back` request.

   > Going back undoes changes to tasks, messages, accounts, sign-ins, passwords, tokens and settings since
   > the backup at `<snapshot time>`.
   >
   > **Access revoked since then comes back.**
   >
   > Workspace files stay as they are. Deleted files will still be missing. Files of newer tasks can remain
   > without their tasks. Go back?

3. Allocate fresh names using UTC time plus a unique suffix, checking for existing databases and folders.
   Stop web and gateway and confirm both are down. Verify or restore the earlier Postgres image as above.
   Record the current database OID. Use `createdb -U tqa -O tqa` for a new `gateway_restore_<time>`.
   Restore there only with `pg_restore -U tqa --exit-on-error`. Require success before proceeding.
   Record the new OID. Never drop a database or restore over the present one.
4. From the maintenance database, with errors fatal, rename `gateway` to `gateway_before_<time>` and the
   restored database to `gateway` in one transaction. On an uncertain commit, re-read both OIDs and names.
   An unexpected connection or failed second rename must leave the original name intact.
5. Before moving any task log, re-identify this project's sandbox network. End only this instance's task
   sandboxes by inspected ID and wait until none remain. Then use the pinned helper to rename
   `storage/runtime-state` to `storage/runtime-state-before-<time>` on the same storage. A later log can be
   ahead of the restored history and prevent the next message. Leave the workspaces themselves alone.
6. Restore the five installed files with their saved owners and modes, using the helper for container-owned
   files. If `[workspaces]` specifies `retention_days`, temporarily set it to zero on the restored installation.
   A restored last-use time can predate recent work. Keep the backup unchanged. Restore the earlier aliases,
   start with the saved Compose file and apply all three start checks against the earlier images and floor.
7. Print the inventory below. Remind the operator to use each needed workspace before restoring its
   retention setting.

### What stays behind (R4–R6)

End every upgrade, return (including an automatic one) and failure with an inventory of what actually
remains. Holding tags keep images on disk. **Even an unfinished `.partial` directory can contain copies
of the keys.** Include every retained tag and partial directory from interrupted attempts. Say when
there are none. On failure give the recovery command first. Keep the inventory available through the
closing report, even if the active locator is cleared.

Print a separate, ready-to-run command for each item, substituting verified, individually shell-quoted
arguments for the names below. These are instructions for the operator **only after** recovery is complete,
tasks have been checked and the copies are no longer needed. The upgrader never executes cleanup commands.

| Retained item | Command to print |
|---|---|
| Each holding tag | `docker image rm --no-prune TAG` by exact tag, never by ID or with force. Warn that removing the last tag can remove the local image. |
| Each unfinished folder and each finished backup | `rm -r -- DIRECTORY` once per verified absolute directory. Never print a wildcard or the backup parent. |
| Each saved or failed-restore database | The full project-specific Compose invocation from R1 followed by `exec -T postgres dropdb -U tqa NAME`. Check its recorded OID and exclude the live database. |
| Each earlier runtime-state folder | The guide's complete digest-pinned, offline helper invocation with the installation mounted at `/install`, followed by `rm -r -- /install/storage/runtime-state-before-<time>` using the actual reserved name. |

If ownership or identity is uncertain, name the conflict and withhold the unsafe command. Never remove a
folder, image, database or volume automatically.

### Failures and interruptions (R4, R6)

| Last known state | Action and result |
|---|---|
| Discovery, confirmation, lock or restore validation fails | Exit 2. Give the specific reason, “Nothing was changed” and the next action. Leave the installation alone. |
| Pull partially moved tags, or candidate check failed | Put aliases back. Leave the running services alone. After verification say “Your installation runs as before” and exit 3. |
| Stop, dump, copy, read-back, space or publication failed before either live edit | Leave incomplete data under an unfinished name. Restore tags and start any stopped earlier services with the old files. Verify before the same message and exit 3. A published verified copy stays usable. |
| Either edit began and the new release never became ready | Stop the failed start. Recover the original Postgres service first if its recreation failed. Offer the verified return. With `--yes` take it automatically. Only a verified return earns exit 4. If declined, keep the backup and journal, report the actual state and exit 3. |
| New release was ready or may have served people | Never silently undo later work. Show the warning and require a deliberate `--back` decision. On failure exit 3. |
| Restore failed before the rename transaction committed | The current database keeps its name. Keep the separate failed restore. Restart the previously verified service if safe, otherwise leave it stopped. Report which is running and exit 3. |
| Swap committed but logs, files, tags or earlier start failed | Keep both databases and the journal. Leave mismatched services stopped. Resume after the swap, without restoring over either copy. Exit 3. |
| Even the attempt to put things back failed | Exit 3 with the observed services, preserved copies and the one command to resume. Never claim the old release runs on the strength of a start command. |

When putting tags back, compare old, expected and actual IDs. If the pull failed before printing its
assignments, inspect the release references and aliases again under the engine lock. Record which targets
actually moved before compensating. Restore moved tags from the saved IDs. For a previously absent alias,
untag only that alias after verifying a separate holding tag protects the image.
Leave an unrelated concurrent change intact and report the conflict. Retain the holding tags for recovery.

On interruption, including a lost terminal, forced kill or reboot, the next invocation finds the locator and
reads the journal before ordinary discovery. Offer **go on** or **go back**. Before publication, back means
undoing tag changes and resuming the old services. Never use a partial dump. Going on repeats an incomplete
capture in a fresh directory while preserving the original tag inventory. After publication use the verified
snapshot for a return. If the upgrade already passed all checks, finish its journal without replaying an
upgrade. During a return, resume the recorded restore attempt. Never start a second restore over the first.

Reconcile a pending effect against reality before repeating it. Check container IDs and state, tag targets,
file hashes, the two database OIDs, and the presence of the reserved state directory. A partial restore gets
a fresh database. A completed swap or log move is never repeated. If facts match neither side, stop and
describe the conflict. Mark the run finished and clear the active locator only after checking the outcome.

Use socket authentication in the Postgres service and stream payloads directly. A command argument, terminal
line, manifest or diagnostic must never contain a password, token, key or database address. Keep secrets
only in the installed files and their protected copies. Pass known sensitive values to `shell.redact`,
including values beyond its default names. Show the last gateway log lines on failure, bounded to 40,
keeping only safe diagnoses after redaction. Suppress unrecognised free text. Give the reason for a config
error without a value from the file. On exit 3 state exactly what runs and print one shell-quoted next
command with the actual installation and backup arguments.

Success returns 0 for a check, dry run, no-op, upgrade or requested restore. After an upgrade, print the
address, **Settings › Status**, **Settings › Environments**, a reminder to send a message in an existing
task, the backup location and the exact `deploy/upgrade.sh --install-dir DIR --back BACKUP` command.

## Consequences

The pause includes capture, verification, migration and start. Space for a second database and private copies
is the price of keeping a usable way back. The script cannot undo external tool effects, recover deleted
workspace files or offer a rolling upgrade. The operator owns the retained copies and their security.

After acceptance, implement discovery first, then backup and upgrade, then restore and recovery, then the
four deferred installation variants, then the guide and changelog. Keep the manual steps. Write each case
first and observe the intended failure. The real-engine cases require an isolated host and maintainer replay.
There is no gateway change, scheduler or web control.

## Links

- [Upgrade contract and order of work](https://github.com/TensorQuay/tensorquay-agent/issues/284)
- [Deployment steps](../../deploy/README.md#upgrading-to-a-new-release), [shared engine](../../deploy/README.md#two-or-more-installations-on-one-host) and [upgrade notes](../../deploy/README.md#upgrade-notes)
- [Before a restart](../admin-guide/README.md#restarting-the-gateway), [administrator's checks](../admin-guide/README.md#upgrading) and [release policy](../DEV-PLAN.md#7-release-process)
- [Architecture](../ARCHITECTURE.md) §§4.4, 5.3, 5.5, 9 and 10, [revision check](../../crates/tqa-types/src/revision.rs) and [restart fixture](../../deploy/tests/fixtures/desktop.json)
- [Upgrade and recovery tests](../TEST-PLAN.md#16c-one-command-upgrade-and-recovery-inst)
- [Runtime waits](../../crates/tqa-runtime/src/limits.rs) and [environment image inspection](../../crates/tqa-gateway/src/admin/environment_images.rs)
