# ADR-0049: A Linux machine as a task environment

## Status

Proposed for [issue #352](https://github.com/TensorQuay/tensorquay-agent/issues/352), step 0. The
[trials](../../tests/bare-host/README.md) exercise Linux facilities, not a working backend. The numbers below
are proposals unless attributed to an existing limit. No product code before acceptance.

## Date

2026-12-30

## Context

A team wants tasks to use existing build trees on a machine behind a router. It accepts no incoming connections.
Several workspaces share its address, so that address cannot identify the caller of the policy proxy. The
[documented HTTPS deployment](../admin-guide/README.md#https-for-peoples-browsers) ends TLS at a reverse proxy.
The gateway cannot authenticate a machine by a client certificate it never sees.

## Decision

### 1. Trust the installation, not a particular server certificate

The administrator starts from a **trusted** HTTPS settings page. The command names the configured `public_origin`;
never derive it from a forwarded header. Refuse redirects, plain HTTP and a browser warning as a basis for setup.
The reverse proxy and its private hop to the gateway are trusted, as for browser sessions.

- For public HTTPS, verify the name, chain and validity against the machine's system authorities on every connection.
- For a private authority, the installation administrator exports **only its public root certificate** from the proxy
  and configures it locally at the gateway for this origin. The gateway validates the CA certificate and computes the
  SHA-256 fingerprint of its DER encoding. Settings displays that value and offers the public certificate for copying.
  The administrator compares it with the proxy's copy. Do not infer a root from a served chain or a browser session.
  The command carries the fingerprint; setup reads the independently copied certificate locally, checks the digest
  before sending anything and trusts only that root for this origin. Still check name, chain and validity. Missing
  or mismatched trust stops setup. Neither the system trust store nor the runtime's site-proxy CA is changed.
- A new leaf under the same authority needs no action. For a changed private root, stop and show “Installation
  authority changed. Verify the new authority on this machine.” A local administrator must compare and install the
  replacement with `sudo tqa-machine trust` using the same independent check. Never learn it from the failed
  connection. A wrong name or untrusted issuer remains a refusal (BH-04). This revises leaf pinning and BH-08 as proposed in the
  [review](https://github.com/TensorQuay/tensorquay-agent/pull/355#pullrequestreview-6557275275).

### 2. Enrol once; prove possession on every link

An administrator creates a single-use grant valid for ten minutes. Prompt without echo or read it from standard
input, never arguments or environment. After verifying HTTPS, send the grant and the machine's newly generated
Ed25519 public key in the body of `POST /api/v1/machines/enrol`. Rate-limit both public routes; keep credentials
out of URLs, logs and events. Store the private key locally outside all workspaces. No SSH key or machine certificate.
Consume the grant and register the unique key in one transaction. Return the machine ID. After a lost response, use
a fresh grant to reconcile the same key, never reactivate a revoked registration or accept a spent grant.

The service opens `GET /api/v1/machines/link` by secure WebSocket upgrade through the proxy. No browser cookie,
forwarded identity or network address authenticates it. The gateway does not expose the runtime listener, database,
administrator API or proxy ports on this route. No arbitrary forwarding, shell or host paths on the machine link.

1. `hello` names the machine, boot ID and both protocol revisions. Bound the entire handshake to 10 seconds.
   Reject unknown machine revisions independently of identity. For every well-formed `hello` on a supported
   revision, issue a fresh session ID and random 32-byte challenge bound to this socket and claimed machine ID.
   Do this even for unknown or revoked IDs; do not disclose registration status.
2. `challenge` returns the session and nonce. Sign the fixed prefix `tqa-machine-link-v1` followed by the nonce,
   configured HTTPS origin, machine ID, session ID, machine revision and runtime revision, in that order. Use
   length-prefixed byte strings (unsigned 32-bit big-endian lengths), canonical origin and ID encodings and fixed
   big-endian 32-bit revisions. Each side constructs the fields from its own configuration and this handshake.
3. `proof` carries the signature. Consume the challenge on the first attempt. Verify against the active key or,
   if none exists, perform the same verification with a dummy key and always reject. Unknown ID, revoked ID and
   wrong signature get the same authentication failure and close behaviour, only after `proof`. Avoid timing
   differences that reveal which IDs exist. Recheck revocation before `welcome` returns the policy revision and
   compatible capabilities or an update notice. Until then accept no inventory, streams or work. Close on expiry,
   reuse or unexpected messages. A successful reconnect fences the old session. Revocation closes sessions and
   streams, stops admission and leaves project files in place.

### 3. Bound the machine protocol per workspace

Machine revision 1 is independent of the [runtime revision](ADR-0026-runtime-protocol-revision.md). Reject unknown
fields, kinds and revisions. Control frames are UTF-8 JSON objects with `revision`, `kind`, `session`, `request_id`
and a typed `body`; only `hello` omits `session`. Binary data carries a session-scoped stream ID, sequence and payload.
Limit **every** frame and reassembled message to 64 KiB before allocation. Disable compression. Specify schemas and
handshake test vectors before step 1 code.

| Exchange | Direction and outcome |
|---|---|
| `inventory` / `health` | Service reports local grant IDs, running instances, capacity and health, at most 100 entries per page. Not proof of a live run. |
| `start` / `stop` / `policy` | Gateway supplies the binding and operation below. Return a decision within 30 s. A repeated ID and body returns the durable result; refuse changed bodies. |
| `open` / `data` / `ack` / `close` | Only bound runtime, relay, connector and policy-proxy streams. Files use the runtime protocol. Fragment larger runtime messages within its existing bounds. |
| `resume` / `error` | Reconcile boot ID, instance, generation and last durable sequence, or return `code`, `message`, `retryable`. |

Admit a workspace only after both ends reserve its share. Per direction and active workspace, allow 64 ordinary
streams sharing 4 MiB of unacknowledged data, plus one dedicated runtime stream with 256 KiB of its own. No stream
gets more than 256 KiB. Reserve a separate 256 KiB machine control queue for authentication, liveness, stops and
flow control. With four slots the bound per direction is 256 ordinary streams, four runtime streams and 17.25 MiB.
Negotiate the smaller slot limit at connection time, subject to local memory and descriptor budgets. Never overcommit;
queue additional work in the existing admission order. Do not lend unused reservations.

Charge queued bytes before reading or forwarding them. Stop granting credit to a full stream or workspace, not to
its neighbours. Acknowledge consumption, not mere receipt into another queue. Refuse excess opens for that workspace
only. Prioritise bounded control traffic, then service ready workspaces round-robin, one frame per turn. Within a
workspace alternate the runtime with ready data streams in rotation when both are busy. Rate-limit control requests
per workspace and coalesce credit updates. Close a stream that violates credit. Test with unread streams in A while B
runs and receives replies.
These are queue and scheduling guarantees, not a promise of independent physical links.

### 4. Reuse placement, leases and recovery

Add `machines` (unique public key, status, version, last contact), `machine_enrolments` (grant digest, expiry,
consumption) and `machine_workspaces` (workspace primary key, machine and local grant unique together, mode,
requested resource limits, devices and policy revision). Keep these records in PostgreSQL across disconnects. Use
foreign keys. Widen the conversation and workspace backend checks, not the installation default. Keep task access
checks, team limits and the existing per-run event sequence. **No second lease table.**

- [Sandbox instances](../../crates/tqa-gateway/migrations/0014_sandbox_manager.sql) remain the authority for task
  placement, counts, lifecycle and cleanup. Reference the binding there and record the boot ID and a fresh generation
  per start. Reserve the instance and take the existing [workspace write lease](../../crates/tqa-gateway/migrations/0027_workspace_lease.sql)
  in one transaction. Fence late operations by generation, including restarts of the same task.
- Bind each endpoint to the authenticated machine, workspace, task and instance generation. The supervisor selects
  the binding from the receiving endpoint, never a name in a request or a shared address. Validate the run token as
  well for runtime traffic. Refuse and audit absent, ambiguous, foreign, expired or superseded bindings. Close affected
  streams on revocation or tighter policy. Keep Docker and microVM address checks unchanged.
- Reuse [socket liveness](../../crates/tqa-gateway/src/link/liveness.rs): ping every 30 s, expire after 90 s without
  a pong. A known disconnect blocks new sends immediately. Use the [runtime limits](../../crates/tqa-runtime/src/limits.rs):
  after 60 s of silence probe with a 5 s I/O timeout; reconnect with full jitter from 250 ms up to 5 s. Do not
  count local relay pongs as gateway contact. Preserve the [two-minute wait for a missing link](../../crates/tqa-gateway/src/manager/link_away.rs)
  when work waits. This is not permission to keep writing for two minutes.
- Only the holder's run heartbeats (30 s) renew the active write lease, not pongs or inventory. Reuse the
  [configured TTL](../../crates/tqa-gateway/src/config/workspaces.rs) (90 s by default) and the existing start and
  [renewal rules](../../crates/tqa-gateway/src/link/renewals.rs). A 20 s break after a normal heartbeat interval
  must leave time to reconnect. Below 90 s, refuse to enable this backend and report “Set
  `workspaces.lease_ttl_seconds` to at least 90 to enable machine workspaces.” Never change the setting silently.
  The existing 10–3600 s range still applies to other backends.
  After a committed renewal the launcher bounds local writes by the remaining grant, measured conservatively from
  the local request time on a suspend-aware monotonic clock. A delayed reply cannot extend the deadline. Stop the
  unit on expiry even without `stop`. Never hand over until the launcher confirms the previous generation is gone;
  a lapsed lease alone is not proof of teardown. Reconcile after reboot before admitting work.

Keep the local runtime journal outside the project in private state keyed by binding and task. Persist accepted
operation IDs and results across service restarts. Acknowledge after durable recording; resume only a matching
live holder within both bounds. Replay journalled events, never commands. An uncertain outcome ends
as `run_interrupted` (“Connection lost; work interrupted”). An offline send stays an unsent draft, never a retry or
Docker fallback: `machine_offline` (“Not sent. Machine disconnected”). Include the machine name and time offline.

### 5. The local administrator sets the ceiling

Treat the unprivileged network service as potentially compromised. Only a local administrator can edit the launcher's
root-owned grant list: opaque grant ID, pinned directory and filesystem identity, permitted modes, designated user,
resource and device ceilings, and approval for new projects under a managed root. The root launcher authenticates
its local socket peer and checks **every** request against that list, current generation and revocation state. Peer
identity alone grants nothing. Reopen beneath the approved root without following symlinks, check identity on the
opened descriptor and mount from it. Reject overlaps, unsafe roots, moves and missing mounts. Never replace a missing
project. A new project gets a generated directory under a locally approved allocation grant, not a caller's path.

| Local operation | Only accepted inputs and effect |
|---|---|
| `start` | Grant ID, task, generation, mode, requested limits, approved runtime version and expiry. Check ceilings and exclusive ownership; start a fixed unit with its own endpoints. |
| `renew` / `tighten` | Grant ID, generation, expiry or lower limits and policy revision. Never widen authority or revive a stopped generation. |
| `status` / `stop` | Grant ID and generation. Report bounded state or close endpoints, stop the cgroup, unmount and retire it. Never delete the project. |

No service-supplied command, executable path, unit properties, mount list, UID or grant creation. Reject unknown
inputs as `workspace_denied` (“Workspace unavailable to this task”). Local withdrawal kills current work even if the
network service is down. Compromise can disrupt work or exercise already delegated rights; it cannot authorise a new
folder, raise a ceiling or enable whole-machine mode locally.

For **kept** mode probe the required operations, not just version numbers. Candidate floors are systemd 249 and
Linux 5.14 with unified cgroup v2. The [trials](../../tests/bare-host/README.md) cover newer combinations only.
If any required operation fails, disable kept mode and name the missing control. Never switch modes automatically.

| Boundary | Enforcer and required behaviour |
|---|---|
| CPU, memory, swap and processes | System units with `CPUQuota`, `MemoryMax`, `MemorySwapMax`, `TasksMax`. Verify effective cgroup files; stop the entire group on teardown. |
| Files | Start with an empty root. Bind only approved read-only tools and inputs, private temporary space, this unit's endpoints and a writable ID-mapped `/workspace`. No host homes, system bus or other service sockets. |
| Processes | Give each workspace its own non-login UID. Use `MountAPIVFS=yes` and `ProtectProc=invisible` (systemd 247+) so tools can read their own `/proc` entries and system statistics, but not other users' process directories, command lines or root links. No privilege gain, capabilities or privileged groups. |
| Devices | Deny devices by default. Explicit GPU access does not reserve GPU memory. |
| Network | Private namespace with loopback only. A local relay exposes the workspace's bound endpoints. Only the policy proxy reaches sites, under the intersection of installation and workspace rules. A port number alone cannot select a destination. |

Keep a stable **on-disk** UID and GID: the existing single owner's IDs or, for a new project, a fixed local owner
chosen at setup, independent of the temporary worker. Map that pair to the worker only in its mount. Never leave a
worker's IDs on persistent files. Reuse a worker identity only after teardown, removal of private scratch and proof
that no files or processes remain under it; quarantine it if uncertain. Keep the disk owner while projects survive
uninstall. Use `mount_setattr(2)` on a detached clone; no dependency on the newer `mount` option. Probe on the actual
filesystem. Refuse NFS and unsupported mappings as `workspace_idmap_unsupported` (“This folder cannot preserve file
ownership. Choose a supported local filesystem.”). No recursive ownership changes, ACL fallback or mode switch.

**Whole machine** requires a separate local grant and a web administrator's choice. Run with the designated user's
rights without the site list; show a persistent warning. Stop on revocation. Neither mode grants machine credentials.

### 6. Deliver the runtime with the machine service

Package the service and a static Linux build of the existing runtime together in a versioned bundle for each
supported architecture. Test the actual binaries on the support matrix, including Ubuntu 22.04; do not copy the
Debian 12 dynamically linked binary onto systems with older glibc.

**Steps 1–4:** a local administrator downloads the matching bundle and compares its SHA-256 with the digest on
the trusted release page before installing or replacing it by hand. Stop on mismatch. This relies on the release
page, not a signature. No automatic updates. The maintainers own the decision on release signing and key rotation.

**Step 5:** enable automatic updates only once the maintainers have established release signing. Use a locally
trusted installer with the release verification key, independent of the proxy and machine keys. The installation
serves the bundle over verified HTTPS. Verify the signed manifest (release, architecture, both revisions, size and
digest of each file), then file lengths and SHA-256 digests. Reject corrupt, incompatible or downgraded bundles.

On upgrade `welcome` advertises the target version. For an incompatible runtime, allow only the update notice,
not work. If even the machine revisions disagree, refuse the link and use the same signed release manifest over
HTTPS, independent of the link protocol. A separate local updater stages the verified release in a root-owned directory;
the network service cannot install code. Drain active runs on their original version, atomically select the new pair,
restart and check the link. Retain the previous verified pair for local rollback on failed startup. If automatic
updates are disabled or fail, display `machine_update_required` (“Update the machine service”) with the single local
command `sudo tqa-machine update`. Refuse new work until compatible. Project files are not part of the update.

## Consequences

A shared kernel is weaker than a microVM. The installation can initiate work on connected machines. Test the launcher,
TLS deployment, stream isolation, proxy rules, minimum versions and recovery independently before claiming support.
Mixed ownership, nested mounts and special permissions need separate evidence before accepting those trees.

## Links

- [Development plan and contract](../design/bare-host-dev-plan.md), [trial results](../../tests/bare-host/README.md).
- [Backend choice](ADR-0006-firecracker-backend.md), [runtime transport](ADR-0015-client-transport.md), [files](ADR-0030-workspace-service-link.md), [network policy](ADR-0035-network-guardrails.md).
- [systemd resource control](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html), [execution environments](https://man7.org/linux/man-pages/man5/systemd.exec.5.html), [Linux cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html) and [ID mappings](https://docs.kernel.org/filesystems/idmappings.html).
