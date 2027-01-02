# ADR-0006: Firecracker backend: per-VM rootless confinement, rootfs pipeline, pinned kernel and VMM

## Status

Accepted (2026-09-26), on the condition stated under Consequences; amended 2026-11-29 (both backends side by side);
amended 2026-12-08 (the task's drives on worker threads past the host page cache, a patched Firecracker, PCI)

## Date

2026-09-26

## Context

Phase 8 adds microVM isolation behind the same `SandboxBackend` trait and `SandboxSpec` as the Docker backend, and
it must pass the same SBX-C and SEC suites (FR-13, M7). ARCHITECTURE §4.3 assumed the Firecracker jailer. The jailer
must be started as root: it creates device nodes in its chroot, enters cgroups and changes uid. An unprivileged
gateway would therefore need a permanent root helper, reachable through a host socket, plus a host bridge, host
nftables rules and `ip_forward`. That is a large standing root surface on every install.

The reference deployment already runs a rootless container engine for the Docker backend. Measured on such a host:
- a rootless container with a namespaced `CAP_NET_ADMIN` can create a tap device and load an nftables ruleset in
  its own network namespace;
- `mknod` fails there, so the jailer cannot run inside it;
- unprivileged user namespaces may be blocked by the host security module, so the backend cannot create namespaces
  itself.

## Decision

1. **One VM per sandbox, each inside its own container** created through the same engine API, network and labels as
   a Docker-mode sandbox. The container runs from a pinned `tqa-vmm` image (`images/vmm/`) with:
   - a read-only root and a private tmpfs;
   - all capabilities dropped except the namespaced `CAP_NET_ADMIN`, `CAP_SETUID`, `CAP_SETGID` and `CAP_SETPCAP`, which
     only the launcher uses (to create the tap, load the rules and become the VMM uid);
   - `no-new-privileges`, the engine's default seccomp profile, and cgroup limits for CPU, memory and pids;
   - only this VM's files mounted: rootfs, kernel, workspace image, state image and the config device.
2. **Firecracker never runs as the container's root.** The launcher sets up the tap and the rules, then execs
   Firecracker as the fixed container uid 10000 with an empty bounding set and `no_new_privs`. Firecracker also
   installs its own seccomp filters. Under a rootless engine that uid maps to a subordinate host uid that owns
   nothing on the host. The per-VM files it opens stay owned by the gateway, which adds one POSIX ACL entry (with a
   matching mask) for that uid on each of them: read-only for the configuration device, read-write for the workspace
   and state images. The storage root must support ACLs, and the preflight checks it.
   **The launcher's window, stated plainly:** from container start until it execs Firecracker, the launcher runs as the
   container's namespaced root, which is the service account on the host under a rootless engine. It runs only a
   fixed script from the read-only image, takes no input from the guest (the VM is not started yet, and afterwards
   the per-VM rules drop everything the guest sends to the container itself), and ends by becoming the VMM uid with
   no capabilities.
3. **The only host root action** grants `/dev/kvm` read-write to that subordinate uid and its matching gid,
   persistently, through a oneshot systemd unit ordered after logind plus a timer that re-applies it, because logind
   resets the device's ACL at seat setup (`deploy/firecracker/host-setup.sh --apply`). The group entry is what holds:
   logind's reset removes user entries only, on every change event of the device (amended 2026-09-28). `--check` needs no root, and `--revert`
   removes the grant. There are no host taps, bridges, nftables rules, sysctls or root services.
4. **Network (ADR-0021 unchanged):**
   - the guest has a /30 link on a tap inside the container's network namespace;
   - nftables there allows only the gateway's address and ports, drops everything else (UDP and DNS included), and
     masquerades the guest behind the container's address on the internal network;
   - the internal network remains a second layer with no route out;
   - the guest has no resolver: init writes a hosts file with the gateway entry only.
5. **Devices:**
   - the rootfs, read-only;
   - the workspace ext4 image, read-write, sized to the quota;
   - the state ext4 image, read-write;
   - the workspace and state images with `cache_type: "Writeback"` (amended 6 Oct 2026, the technical lead, after
     PERF-012's microVM half): the guest's flush becomes an `fsync` of the image on the host, so a task's `fsync`
     survives a host crash as on the Docker backend's bind mount. Firecracker's default, `Unsafe`, offers the guest no
     flush, which risks the guest filesystem as well as the last writes. The read-only rootfs and config device, and the
     exit record (read while the host is up), keep the default. The engine stays `io_engine: Sync`; `Async` (a
     developer preview in v1.17.0) is only an experiment for now (SBX-F-039). Superseded on 8 Dec 2026: the workspace
     and state drives use `Async`, which in our build is worker threads past the host page cache (see the amendment
     below);
   - a read-only config device (one JSON document of at most 64 KiB, zero-padded) with the runtime token and non-secret settings.
   The token never appears on the kernel command line, in the VMM configuration, in the container's environment or
   labels, or in inspect output (ADR-0018). The guest init copies it to a tmpfs file readable only by the sandbox
   user.
6. **Guest init** is a new crate, `tqa-vm-init`: a small static binary with no workspace dependencies, installed
   into the rootfs as PID 1. Before it execs the unchanged runtime with the same paths and variables as Docker mode,
   it:
   - mounts the devices;
   - applies the pids limit in a guest cgroup;
   - enters a private PID namespace;
   - drops to uid 1000 with no capabilities and `no_new_privs`;
   - installs a seccomp deny-list equivalent to the Docker default profile.
   The runtime does not filter itself, so Docker mode is never double-filtered.
7. **Rootfs pipeline, OCI image to ext4:**
   - it runs without host root, inside a pinned builder container, so image ownership is preserved;
   - it adds only the guest init and the image's process configuration (user, environment, working directory,
     entrypoint), which an exported filesystem does not carry;
   - `mkfs.ext4 -d` runs with a fixed UUID, hash seed and time;
   - a digest manifest records the source image identity, the protocol-revision label, the rootfs and its content
     tree digest, the init and runtime binary hashes, and the builder; the kernel build writes its own manifest;
   - the backend refuses a rootfs or kernel whose hash differs from its manifest.
8. **Pins:**
   - Firecracker v1.17.0 (x86_64 release archive, Apache-2.0), the first release with official support for 6.18
     guest kernels. The image build verifies the archive against the release's published checksum file, and both
     hashes are recorded in the VM host image and the kernel manifest. Since 8 Dec 2026 the image builds v1.17.0 from
     the tag's source archive (SHA-256 pinned) with one patch (see the amendment below);
   - the guest kernel is Linux 6.18.54 longterm, built locally from the kernel.org archive (verified by SHA-256) with
     Firecracker's 6.18 guest configuration plus a committed fragment;
   - the kernel is GPL-2.0-only, and is an aggregated artefact that is never linked;
   - whether a release ships a kernel binary is a Product Owner decision; until then it is built locally and not
     distributed. Decided 30 Nov 2026 (18.3.1): a release publishes the VM host image (`tensorquay-agent-vmm`,
     amd64) and no kernel binary; `deploy/microvms.sh` (and `deploy/install.sh --microvms`) builds the kernel on the
     user's computer from the release's checkout.
9. **Snapshots** (SBX-F-008, PERF-011 restore) remain a stretch goal. They need the VMM API and a fresh token after
   restore.

## Consequences

- **Escape boundary, stated plainly:**
  - code that escapes the guest through KVM or Firecracker runs as an unprivileged subordinate host uid;
  - it has no capabilities, seccomp-filtered, in a private mount namespace on a read-only root, where only this
    VM's own images are visible;
  - it cannot read other workspaces, the gateway's files or the engine socket, because they are neither mounted
    nor owned by that uid;
  - it can reach the gateway's address on the internal network, as the guest already can;
  - this is at least the Docker-mode boundary with KVM in front of it, and it matches the jailer's model
    (dedicated uid, chroot, cgroup, seccomp) without a root launcher.
- A container engine is required on Firecracker hosts, and VM teardown is container removal. Taps and rules vanish
  with the network namespace, so a host reboot leaves nothing to clean except exited containers, which
  reconciliation removes.
- `stats` reports the host view: vCPU time and the resident guest memory. Guest process counts are not visible from
  the host.
- An idle VM reserves its memory until destroyed, so idle windows are shorter (ARCHITECTURE §4.4).
- If the gateway's address changes while VMs are running, their rules go stale and the dead-agent path recreates
  them. Deployments may pin the gateway's address.
- Known risk: host kernels outside Firecracker's tested host matrix (5.10, 6.1, 6.18) are supported on a best-effort
  basis. `host-setup.sh --check` warns, and PERF results record the host kernel.
- Known risk: Firecracker v1.17.0 has no patch release yet. The pin moves to v1.17.x when one ships; v1.16.x does
  not support 6.18 guest kernels.
- ARCHITECTURE §4.3 follows this record. SBX-F-003 checks the VMM posture: it runs as a non-root uid distinct from
  the service account, in a private mount namespace on a read-only root, with no capabilities, no_new_privs,
  seccomp and cgroup limits.
- **Conditional acceptance.** The Product Owner accepted the rootless per-VM design on condition that it works. If
  KVM access, networking, performance (PERF-011) or the SBX-C and SEC suites fail on this backend, the evidence
  goes back to the Product Owner, and the jailer with a root launcher (the first rejected alternative) is
  reconsidered.
- The dependency-direction table gains `tqa-vm-init` with no workspace dependencies.

Alternatives rejected:
- the jailer with a root helper: a permanent privileged API on every host;
- the jailer inside the container: it cannot create device nodes there;
- Firecracker as the container's root: under a rootless engine that is the service account, which owns the engine
  socket and every workspace;
- the metadata service for the token: it is reachable by any guest process over the network, and the token is
  visible through the VMM API.

## Amendment: Docker and microVM sandboxes side by side, chosen on Settings (29 Nov 2026)

The Product Owner asked for the microVM backend to be usable from the product: an administrator sees, and can
change, where tasks run on Settings › Environments, not only in `gateway.toml`. A workspace is shared by several tasks
of different environments in turn, and its storage follows the backend (a host folder for Docker, an ext4 image for a
microVM, which has no shared filesystem), so the unit that runs in one or the other is the workspace (the design note
`docs/design/microvm-switch.md`, option B, chosen on 29 Nov 2026).

- **Each workspace records its backend** (migration 0112): `docker` or `firecracker`, fixed when it is made. A new
  workspace takes the administrators' choice (one versioned row, audited under `sandboxes`), else `[runtime] backend`;
  a fork or a helper's copy takes its source's; a task runs on its workspace's backend. An upgrade gives a used
  workspace its tasks' backend, and the gateway's start gives an unused one the configured backend.
- **The Desktop runs only in Docker:** a new Desktop workspace is a Docker one whatever is chosen, and a Desktop task
  on a microVM workspace is refused before it starts (`409 desktop_needs_docker`).
- **Both backends run in one gateway.** The configured backend must connect for the gateway to start; a `[firecracker]`
  section beside Docker connects microVMs too, and a failed connect leaves the reason for the page, never a stopped
  gateway. Each sandbox is created, watched and removed by the engine of its own kind; listings and sweeps cover both.
- **MicroVMs beside Docker have their own network and instance.** On one sandbox network the two backends' sweeps took
  each other's sandboxes: Docker's start-up network sweep retired every instance container without a network label
  (every VM host) as legacy, and the microVM sweep removed every per-sandbox folder named after the network that it
  did not own (Docker's token folders). Beside Docker, microVMs run on `[firecracker] network` (by default `[sandbox]
  network` with `-vm`), which the gateway makes once, internal, from a free /24 that no network or route overlaps,
  and attaches its own container to at the subnet's second address, the one address every VM's rules allow (unless
  `gateway_address` names a network an administrator made). The network is labelled as the Docker instance's, so the
  pool check counts it as its own, but never with the per-sandbox subnet label, so the network sweep never takes it.
  An installation whose configured backend is microVMs keeps `[sandbox] network` and runs only them, as before.
- **Root filesystems are built by the gateway,** through `FirecrackerBackend::build_rootfs`, the same steps as
  `images/rootfs/build_rootfs.py` and the same bytes: when an administrator chooses microVMs or asks on the page, one
  environment at a time, in the background. Beside Docker, the environment checks read root filesystems only when
  microVMs are the configured backend, so an environment stays offered for Docker workspaces without one; a microVM
  task in an environment without one fails to start, and the page says which are missing.
- **What stays the same:** the escape boundary, the host's one root action, the per-VM confinement, and an existing
  installation's behaviour until someone changes the choice. An existing workspace keeps the backend it was made with:
  moving one, first planned for 18.3.1, was dropped by the product owner on 4 Dec 2026.
- Tests: GW-U-242, GW-U-243, GW-I-055, GW-I-403, GW-I-404, SBX-U-026, SBX-U-027, SBX-D-010, SBX-F-040, WEB-U-555.

## Amendment: a task waits for its environment's build (30 Dec 2026)
A new VM host image makes every root filesystem outdated, so after an upgrade the gateway builds each one anew, for some
minutes. Until 18.6 a message to a microVM task was refused meanwhile, and a new workspace was made in Docker, for good.

- **A start whose build runs or waits its turn waits in the line,** with the reason `environment_build` (GW-I-745). It
  asks for nobody's place and holds nobody up, its neighbours in the workspace included (GW-I-747). The build's end lets it
  go; after a failed build the start is tried and says what is missing (GW-I-748). While the gateway still looks what to
  build, for a minute at most, it waits too (GW-I-746).
- **A slow moment fails no build:** its small steps have five minutes, not an ordinary engine call's bound (SBX-U-033),
  and a build that ends in a timeout is tried once more by itself (GW-U-355). After any other failure, or a second
  timeout, it stays failed until **Build them now** or a restart.
- **A new workspace goes where it was wanted** while a build is under way. It goes to Docker only where microVMs can't run,
  or its environment's file system is missing with no build under way; Settings and Status say so (GW-U-353, WEB-U-912).
- **Where microVMs are the configured backend,** a file system on its way is no reason to refuse the environment, and each
  build's end has its environments checked again (GW-I-750; ADR-0032).
- **A page's reads and presses start nothing meanwhile:** `409 sandbox_not_ready` (GW-I-749).
- Known limit: a microVM that dies during the build is started again by its own retries, not through the line. When these
  are used up, the next message waits as above and takes the run up again.

## Amendment: the task's drives on worker threads, past the host page cache, with PCI (8 Dec 2026)

PERF-012 holds a microVM's disk work to 70 % of the host's. It failed on writes, and the Product Owner held 18.4.0 for
a proper fix, with no waiver (7 Dec 2026). There were two causes:

- **Every write was copied twice.** It went into the guest's page cache, then through Firecracker's one-at-a-time
  `Sync` engine into the host's page cache, and only then to the disk.
- **Small random writes dirtied large folios.** 6.16+ ext4 uses large folios, so a small random write dirtied a
  whole folio and throttled the writer long before the disk was busy.

Older or capped guest kernels traded random for sequential writes and never passed. So did Cloud Hypervisor, larger
requests, and direct I/O one request at a time. Direct I/O with many requests in flight passed every run (33 of 33).
Firecracker's only way to do that is its io_uring engine, a developer preview, and Docker's default seccomp profile
refuses io_uring. The Product Owner asked how other sandboxes handle disk speed, and recalled that microVMs exist for
isolation. They then chose worker threads over io_uring (8 Dec 2026): no host kernel interface that a VMM escape could
newly reach.

- **Our own Firecracker build.** The VM host image builds v1.17.0 from the tag's source archive (SHA-256 pinned) with
  `images/vmm/firecracker/firecracker-block-threads.patch`, which is Apache-2.0 and described in that folder's README.
  The patch makes four changes:
  - `io_engine: "Async"` runs each drive's requests on worker threads (4 by default). A lone read runs on the VMM
    thread.
  - A writable `Async` drive opens with `O_DIRECT` when the file takes 512-byte direct I/O, and as before otherwise.
  - No seccomp filter allows io_uring. The vmm filter gains `preadv` and `pwritev`.
  - Each worker installs the vmm filter on itself before it takes any request, and before the event loop runs.
  `firecracker.json` records the source, patch and binary hashes, and the binary is built, not downloaded.
- **The workspace and state drives use `Async`**, keeping `Writeback` (SBX-F-039). The rootfs, config and exit
  drives keep Firecracker's defaults.
- **PCI.** The VMM runs with `--enable-pci` and the guest no longer boots with `pci=off`. Without it, random write
  stayed at 0.17–0.64. PCI is generally available since Firecracker 1.13 (only device hot-plug is a preview), and the
  kernel build checks `CONFIG_PCI`, `CONFIG_PCI_MSI` and `CONFIG_VIRTIO_PCI`. It is the one guest-facing change: the
  guest drives Firecracker's PCI transport instead of MMIO.
- **Guest write-back.** The guest init sets `vm.dirty_background_bytes` to 4 MiB, so write-back runs beside the
  writer, and `vm.dirty_ratio` to 60. The one-second expiry and the `commit=1` journal are unchanged.
- **Mixed releases.** `gateway.toml` pins the VM host image by ID, so a gateway can meet an older image after an
  upgrade, or a newer one after going back. The image carries the label `org.tensorquay.vmm.block-io=threads`. The
  gateway reads it once when the backend starts, and sends `Async` drives and no `pci=off` only to an image with it;
  stock Firecracker's `Async` engine is io_uring, which the VM host's profile refuses. The launcher enables PCI unless
  the kernel command line turns it off. Every combination starts VMs, at the old speed until both are new (SBX-F-041).
- **Licences.** Firecracker and the patch are Apache-2.0. libseccomp (LGPL-2.1) is a build tool for Firecracker's
  filters only, and the image build fails if any of it is in the binary. The guest kernel stays GPL-2.0, built on
  the user's computer (point 8). The Product Owner chose a plain notice when microVMs are added, with no prompt
  (8 Dec 2026; `deploy/firecracker/README.md`, section 8).
- **What stays the same:**
  - the escape boundary and the container's seccomp profile (Docker's default);
  - the VMM's uid, capabilities and `no_new_privs`;
  - the durability of a task's `fsync`, which is still an `fsync` of the image;
  - the `Sync` path, for any drive whose file refuses direct I/O.
- **Results** (8 Dec 2026, PERF-012 with one warm-up and 14 rounds per run, on the release candidate's gateway with
  Docker's default profile): all 18 runs at the default four workers passed with PCI, at one and two vCPUs, and so
  did 3 at eight. The lowest run, at one vCPU, measured random read 0.75 and random write 0.73, against 0.70. Each
  image read back a 64 MiB file exactly.
- **Consequences:**
  - We maintain a patch. Every Firecracker update re-applies it and reruns its unit tests, PERF-012 and the microVM
    gates (the README).
  - The VM host image now compiles Firecracker: a few minutes in the release build, nothing on a user's computer,
    which pulls the image.
  - Task data no longer stays in the host's page cache. A VM's reads of its own data come from the disk (or the
    guest's cache), and the host keeps that memory.
  - Drive patching and drives added after boot cannot use `Async`. Our launch uses neither.
- **Tests:**
  - SBX-F-039 (the drives' engine) and SBX-F-041 (PCI on);
  - SBX-F-003 (every VMM thread, the workers included, carries Firecracker's own filter on top of the engine's);
  - the guest probe's write-back settings;
  - the patch's unit tests;
  - PERF-012.

## Links

- PRD FR-13, M3, M7, NFR-1; ARCHITECTURE §4.3, §4.4, §4.5 and §12; DEV-PLAN Phase 8
- ADR-0018, ADR-0021; TEST-PLAN §11.3 SBX-F-001…015, SBX-C-005, SBX-C-007, PERF-011
