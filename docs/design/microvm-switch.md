# Choosing Docker or microVM sandboxes from Settings

**Status:** proposal for the product owner's decision (28 Nov 2026). No code until it is approved.
**Asked for:** the product owner, 28 Nov 2026: "I want the microVM feature also out": an administrator sees, and can
change, whether tasks run in Docker containers or in microVMs, from Settings › Environments, not only in
`gateway.toml`.

## 1. How it works today

- **One backend per installation.** `gateway.toml` `[runtime] backend = "docker"` (the default) or `"firecracker"`
  (ADR-0006; PRD FR-13: "Backend choice is per install; a conversation never changes backend").
- **A workspace's storage follows the backend.** On Docker a workspace is a folder on the host, bind-mounted into
  the sandbox. On microVMs it is an ext4 disk image sized to the workspace's quota, attached to the VM (ADR-0006 §5).
  The gateway branches on this in 19 places (`uses_block_images()`): the Files panel, uploads, downloads, changes,
  previews, quotas, forks, clones and agent teams' copies. On microVMs, the gateway reads a workspace's files through
  the sandbox's own runtime, and 13 file paths answer `files_unavailable`.
- **Setting up microVMs needs the host once:** `/dev/kvm` granted to the VM runner's user (one root action,
  `deploy/firecracker/host-setup.sh --apply`), the VM host image, the guest kernel, and a root filesystem built for
  every environment image (`images/rootfs`).
- **The Desktop environment runs only in Docker** (gate 11's known limit).
- **The page shows none of it.** An administrator can't tell which backend runs, except from a failure on Status.

## 2. The constraint that decides the design

A workspace is shared: several tasks, of different environments, use it in turn (a Workstation task, then a Desktop
task, then a helper's copy). The same workspace can't be a folder for one task and a disk image for the next. So the
unit that runs in Docker or in a microVM has to be **the workspace**, not the environment.

## 3. Options

| | What the administrator does | What happens | Cost |
|---|---|---|---|
| **A. Per installation, with a conversion** | Settings › Environments: "Run tasks in microVMs", then confirm | The gateway stops every sandbox, converts every workspace (folder ↔ disk image), and restarts on the new backend | About 1 week. Downtime grows with the data; a failed conversion needs a careful way back. |
| **B. Per installation, for new workspaces (recommended)** | The same switch | New workspaces use the new backend at once; existing workspaces keep theirs until moved; both backends run side by side | About 1.5–2 weeks. No downtime, no bulk conversion; each workspace states its backend. |
| **C. Per environment** | A switch on each environment | Conflicts with shared workspaces (§2): needs B's per-workspace backend plus rules on which environments may share a workspace | About 3 weeks; the rules confuse people. Not recommended. |

## 4. The recommended design (B)

**Settings › Environments** gets a "Where tasks run" section above the list:

```
Where tasks run
  ( ) Docker containers   (•) microVMs (Firecracker)
  This computer is ready for microVMs: KVM ✓  VM runner ✓  guest kernel ✓
  New workspaces run in microVMs. 12 workspaces still run in Docker containers: they move when you move them.
  Desktop runs only in Docker containers, so a Desktop task always uses a Docker workspace.        [ Save ]
```

- **Readiness, checked before the switch can be saved.**
  - **KVM access:** the gateway starts a short-lived VM-runner container that tries `/dev/kvm`.
  - **The VM host image and the guest kernel are present.**
  - **Storage:** the storage folder supports POSIX ACLs.

  Each check is said in words, with the fix. The one root step is shown as the exact command for the host's
  administrator, because a browser can't run it.
- **Root filesystems are built by the gateway,** not by hand. Saving "microVMs" starts a build for every
  environment's image (built-in and custom), with progress on the page. A new custom image is built when it is
  added. An environment whose root filesystem isn't ready yet can't start a microVM task, and the page says so.
- **Each workspace records its backend** (a new column, a migration): `docker` or `firecracker`, fixed at creation
  from the installation's choice then. Tasks on a workspace use its backend. Forks, clones and helpers' copies
  inherit it.
- **Both backends run side by side.**
  - **Cleanup:** each backend's sweep and reconciliation claims only its own containers (a label per backend,
    where today one instance label covers both), so neither treats the other's sandboxes as left behind.
  - **Admission:** the slots and the idle-desktop give-way count both kinds.
- **File access by workspace:** the 19 `uses_block_images()` branches ask the workspace's backend, not the
  installation's.
- **Moving a workspace** (Settings › Sandboxes or the workspace's menu, administrators only): "Move to microVMs" or
  "Move to Docker". It waits until no task holds the workspace, converts folder ↔ disk image, checks the copy, then
  swaps. It can be added after the first release of B.
- **Desktop stays Docker-only:** a Desktop task in a microVM workspace is refused before it starts: "Desktop needs
  a Docker workspace; start it in a new workspace."
- **What stays the same:**
  - `gateway.toml`'s `backend` becomes the default for new workspaces, and the page's choice overrides it;
  - existing installs behave exactly as before until someone changes the choice;
  - the security posture of each backend is unchanged.

## 5. Tests and evidence before release

- **Unit:** readiness checks; the workspace backend at creation, fork, clone and copy; Desktop's refusal.
- **Both backends side by side on the real stack:**
  - a Docker workspace and a microVM workspace running tasks at once;
  - each sweep leaving the other's sandboxes alone;
  - the Files panel, uploads, downloads and previews on both;
  - a gateway restart.
- **The microVM suites** (firecracker, KVM gate, PERF-011 and PERF-012), with a Docker workspace present.
- **A real walk:** switch, build progress, the first microVM task, the not-ready messages.

## 6. Decisions for the product owner

1. **B (recommended), A, or C?**
2. **Release:** 18.3.0 with B (around 12 December), or 18.3.0 with the small items plus the "Where tasks run" line
   only (around 2 December), and B in 18.4.0?
3. **Moving a workspace:** in the first release of B, or right after?
