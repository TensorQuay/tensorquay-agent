# ADR-0049: A Linux machine as a task environment

## Status

Proposed for [issue #352](https://github.com/TensorQuay/tensorquay-agent/issues/352). Step 0 only. The trials
below concern Linux facilities, not a working backend. The wire limits and support floors are proposals for review.

## Date

2026-12-30

## Context

A team wants tasks to use existing build trees and tools on a machine behind a router. The machine cannot accept
incoming connections. Its workspaces share an address, so the address cannot identify the caller of the policy
proxy. An SSH shell would provide neither a workspace boundary nor the existing runtime's file and recovery protocol.

## Decision

### 1. Enrol once, authenticate on every connection

An administrator creates a single-use grant valid for ten minutes. The setup command carries the installation's
HTTPS origin and certificate fingerprint from the authenticated settings page. Verify both before submitting the grant.
A mismatch stops setup; renewal requires explicit local acceptance of the new fingerprint. Never change system trust.
The machine generates its own key pair and stores the private key outside all workspaces. No SSH key is involved.

Use `POST /api/v1/machines/enrol` for the grant and a certificate request. Rate-limit it, reject redirects and keep
credentials out of URLs, logs and events. Consume the grant and register the public key in one transaction. Use a
machine client certificate for mutual TLS on the link. On an interrupted setup, reuse the local key; if issuance was
not recovered, require a fresh grant and reconcile the same registration. Never accept a spent grant. Revoking a
machine invalidates its sessions and certificates, stops admission and leaves all project files in place.

### 2. One outbound connection, not a public runtime listener

The service opens `GET /api/v1/machines/link` by WebSocket upgrade over TLS. Verify the client certificate at the
gateway against the active registration, not a forwarded header. Deployments that cannot deliver this TLS handshake
must refuse the feature. Keep the runtime listener, database, administrator API and proxy ports off this route.
The authenticated service can report inventory, accept work and carry typed streams for its own bindings only.
There is no arbitrary host/port forwarding, host shell or page-selected filesystem path on the machine protocol.

### 3. Version and bound the machine protocol

Use revision 1 independently of the [runtime revision](ADR-0026-runtime-protocol-revision.md). Reject unknown
fields, kinds and revisions. A control frame is a UTF-8 JSON object with `revision`, `kind`, `session`, `request_id`
and a kind-specific `body`. Scope stream IDs to the session. Use binary data frames with stream ID, sequence and
payload. Enforce limits before allocation; disable compression. Define the exact schemas before step 1 code.

| Exchange | Direction and contents | Bound or outcome |
|---|---|---|
| `hello` / `welcome` | Service reports versions, capabilities and boot ID; gateway supplies a fresh session and policy revision. Only `hello` omits the session. | 10 s handshake; refuse incompatible peers before work. |
| `inventory` / `heartbeat` | Service reports local grant IDs, live leases, capacity and health. | 100 entries per page; heartbeat every 10 s, offline after three misses. |
| `start` / `stop` / `policy` | Gateway supplies a lease, local grant ID, mode, limits and policy revision. Service acknowledges or refuses. | 30 s for a decision. The same request ID and body return the recorded result; reject changed bodies. |
| `open` / `data` / `ack` / `close` | A bound runtime, relay, connector or policy-proxy stream. Files use the runtime protocol. | 64 KiB per frame including control; 64 streams per machine; 256 KiB unacknowledged per stream and 4 MiB per machine. Pause senders at either cap; reserve control capacity. |
| `resume` / `error` | Reconcile lease, boot ID and last durable sequence, or return `code`, `message`, `retryable`. | Keep accepted work for 60 s from the last heartbeat. A stale session cannot send new work. |

A local lease expires without renewal even if the gateway cannot send `stop`. Persist accepted operation IDs and
results across service restarts. Acknowledge after durable recording; replay events, not commands. An uncertain
command outcome ends as interrupted. A send while offline stays an unsent draft, never an automatic retry. Never
substitute Docker. Report `machine_offline` (“Not sent. Machine disconnected”), `machine_update_required` (“Update
the machine service”), `workspace_denied` (“Workspace unavailable to this task”) or `run_interrupted` (“Connection
lost; work interrupted”). None permits automatic resubmission of a user message.

### 4. A binding, not a shared address, identifies each workspace

Add `machines` (unique public key, status, version, last contact), `machine_enrolments` (grant digest, expiry,
consumption), `machine_workspaces` (unique workspace and unique machine/local-grant pair, mode and policy revision)
and `machine_leases` (binding, task, generation, expiry and durable cursor). Enforce foreign keys and one active
lease per workspace. Widen the conversation and workspace backend checks in a new migration, not the default-setting
check. Keep existing workspace access checks, team limits, event sequences and per-run tokens.

The gateway issues a stream binding for the authenticated machine, workspace, task and current lease generation.
The local supervisor associates each private endpoint with one binding; the task cannot supply a different identity.
Validate binding and run token for runtime traffic. Identify proxy traffic by the bound endpoint, never by source
address. Refuse and audit missing, foreign, ambiguous, expired or superseded bindings. Close affected streams on
revocation or policy tightening. Docker and microVM address checks remain unchanged.

### 5. Enforce limits on the machine

Setup needs local administration. Keep the network-facing service unprivileged. A root-owned local launcher accepts
only fixed operations on validated grants from the service, not arbitrary unit properties or command lines. The local
administrator approves existing projects and whole-machine access. A new project gets a generated directory under
the managed root. Pin its filesystem and directory identity, reject overlaps and unsafe roots, and revalidate before
every mount. A moved or missing project is an error, never an invitation to create a replacement.

Proposed minimum for **kept** mode: systemd 249 and Linux 5.14 with unified cgroup v2. These are candidate product
floors for every row, not upstream introduction dates or evidence of compatibility. Probe each required operation;
versions alone never qualify a machine. The [trials](../../tests/bare-host/README.md) cover one newer combination.

| Boundary | Enforcer and required behaviour |
|---|---|
| CPU, memory, swap and processes | systemd system units with `CPUQuota`, `MemoryMax`, `MemorySwapMax` and `TasksMax`. Verify the effective cgroup files; stop all processes in the unit's cgroup on teardown. |
| Files and identity | A dedicated non-login UID, minimal mount view with read-only programs and approved inputs, private temporary space and a writable `/workspace`. Prefer an ID-mapped mount for an existing single-owner tree. Refuse unsupported mappings rather than rewriting ownership or ACLs. |
| Processes and devices | Separate users, restricted process visibility, no privilege gain, no inherited capabilities, privileged groups or host sockets. Deny devices by default. Explicit GPU access does not reserve GPU memory. |
| Network | A private network namespace with loopback only. A trusted local relay provides bound endpoints to the gateway. Only the policy proxy reaches sites, under the intersection of installation and workspace rules. A port restriction alone cannot select the destination. |

If a required control fails, kept mode is unavailable. Never switch to whole-machine mode automatically. That mode
requires a local grant and a web administrator's choice. It uses the designated user's rights without the site list;
show a persistent warning. Stop work on revocation. Neither mode grants the runtime machine credentials.

## Consequences

A shared kernel is weaker than a microVM. The installation can initiate work on connected machines. Test the launcher,
TLS deployment, stream isolation, proxy rules, minimum versions and recovery independently before claiming support.
Mixed ownership, nested mounts and files with special permissions need separate evidence before accepting those trees.
The ACL trial lost ownership on replacement; do not use it as a fallback. No product code until this ADR is accepted.

## Links

- [Development plan and contract](../design/bare-host-dev-plan.md), [trial results](../../tests/bare-host/README.md).
- [Backend choice](ADR-0006-firecracker-backend.md), [runtime transport](ADR-0015-client-transport.md), [files](ADR-0030-workspace-service-link.md), [network policy](ADR-0035-network-guardrails.md).
- [systemd resource control](https://www.freedesktop.org/software/systemd/man/latest/systemd.resource-control.html), [execution environments](https://man7.org/linux/man-pages/man5/systemd.exec.5.html), [Linux cgroup v2](https://docs.kernel.org/admin-guide/cgroup-v2.html) and [ID mappings](https://docs.kernel.org/filesystems/idmappings.html).
