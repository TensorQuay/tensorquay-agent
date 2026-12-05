# Moving a workspace between Docker and microVMs

**Status:** not planned. On 4 Dec 2026 the product owner decided that a workspace keeps the backend it was made with, so
there is no move; this note is kept for the record. Before that: decided, 30 Nov 2026, when the product owner delegated
the four choices ("you decide for me, after a good explore"), and section 5 records them. On 29 Nov the owner decided
the per-workspace backend for 18.3.0 and moving a workspace "right after" ([microvm-switch.md](microvm-switch.md) §4).
Sections 2 and 3 are the proposal as written; where section 5 differs, section 5 holds.

## 1. Where 18.3.0 leaves it

- Each workspace records its backend when it is made, and keeps it. Its tasks run there, and forks and copies inherit
  it.
- A Docker workspace is a host folder. A microVM workspace is an ext4 disk image the size of its quota. The gateway
  never mounts an image. It reads one only through the runtime inside the VM (ADR-0030).
- A task's state (the runtime's journal) follows the same rule: a folder on Docker, a small image on microVMs.
- When an administrator switches new workspaces to microVMs, every existing workspace stays on Docker. Nothing moves it
  today.

## 2. What people see

- **On a workspace's own menu** (Workspaces page; its owner): "Move to microVMs" when the installation's choice is
  microVMs and this workspace runs in Docker (and "Move to Docker" the other way). The confirm says how long the move
  takes for its size. If the workspace holds Desktop tasks, the confirm also says the Desktop needs a Docker workspace.
- **On Settings › Environments** (administrators): "12 workspaces still run in Docker containers. [Move them]". The
  workspaces move one at a time in the background, each when it is idle. The page shows counts only: administrators
  never see workspace names (the Sandboxes page's privacy rule).
- **While a workspace moves,** a new task on it is refused with a message: "This workspace is moving to microVMs. It's
  ready in about a minute." Its Files panel is unavailable until the move ends.
- **If a move fails,** the workspace stays where it was, unchanged, and the menu says why.

## 3. How a move works

1. **Mark the workspace as moving** in the database. New sandboxes on it are refused.
2. **Wait until no sandbox holds it.** A run in progress finishes, and idle sandboxes are stopped as an
   administrator's Stop does (the task resumes on its files later). No journal is mid-run after this step.
3. **Copy, never touching the source,** in a short-lived helper container. It uses the VM host image (which already
   formats new workspace images), with no network, uid 10000, all capabilities dropped, the source read-only and only
   the target writable.
   - **Docker → microVM:** `mkfs.ext4 -d` builds the image straight from the folder, without mounting anything. A
     folder larger than the quota is refused before the copy.
   - **microVM → Docker:** e2fsprogs' `debugfs rdump` writes the image's files into a new folder.
   - **Each task's state** on the workspace is copied the same way.
4. **Check the copy:** the runtime's manifest of the image (ADR-0030) must equal the gateway's manifest of the folder,
   with the same walker: every path, size and SHA-256. For a move to microVMs, the check starts a VM on the new image
   with no model.
5. **Swap** the workspace's and its tasks' backend in one transaction, then delete the source.
6. **If anything fails before the swap,** delete the partial target and clear the mark. A gateway restarted mid-move
   does the same at start, as fork recovery does.

**Security.** The image is untrusted: inside its VM the model can write any bytes to its disk, so `debugfs` parses
input an attacker controls. It runs in a container as isolated as a Docker sandbox, with nothing to reach and nothing
to steal. That workspace's next task runs in a Docker sandbox anyway, so the move adds no new exposure. The gateway
itself still never mounts or parses an image. ADR-0006 gets an amendment saying so.

**Cost:** about 4–6 days, with tests:

- unit tests and DB tests;
- both directions on this machine's KVM, with a gateway restart mid-move, a full disk, a failed check, a busy
  workspace and a workspace with Desktop tasks;
- the menu and the Settings line in e2e;
- a real walk.

## 4. Questions for the product owner (my recommendation first)

1. **Who moves:** the workspace's owner from its menu, plus the administrator's "Move them" in bulk (recommended). Or
   administrators only, which would need a list of workspaces that respects the privacy rule.
2. **How the copy is made:** e2fsprogs in a helper container (recommended: fast, little new code). Or through the
   runtime: a new "archive" request over the link (a protocol revision, every runtime image rebuilt, slower), so only
   the guest kernel ever reads an image.
3. **The old copy:** deleted once the check passes (recommended). Or kept for 7 days, which doubles that workspace's
   disk use.
4. **A task started during the move:** refused with the message above (recommended). Or queued until the move ends.

## 5. Decisions (30 Nov 2026, 19:3x; the owner: "you decide for me, after a good explore")

1. **Who moves:** the workspace's owner from its menu, and administrators in bulk ("Move them", counts only). A move
   goes only toward the installation's choice, so a member can never take a workspace out of microVMs the
   administrator chose. A workspace made for the Desktop is never offered a move (it is always Docker).
2. **How (and which way):** 18.3.1 moves workspaces **to microVMs only**, with `mkfs.ext4 -d` in a no-network helper
   container: it reads the host folder and writes the image, so no image is ever parsed on the host or in a helper.
   The other way waits: a microVM workspace stays usable while the host is ready for microVMs, even with Docker as
   the choice. When it comes, it goes through the runtime (a link "archive" request): only the guest kernel reads the
   image, and the gateway enforces the quota while it writes the folder. Explored and rejected: `debugfs rdump` in a
   helper, because a crafted image can attack e2fsprogs (past CVEs) and can claim huge files that fill the disk.
3. **The old copy:** deleted once the check passes. The check compares every file's bytes (SHA-256), hidden ones
   included, not the manifest's skip list. Keeping copies would double the disk for every workspace a bulk move
   takes.
4. **A task started during the move:** it waits, as a message waits for a slot today, with the line "Waiting: this
   workspace is moving to microVMs" and Cancel. It starts when the move ends, on the old backend if the move failed.
   People don't have to type anything again.
