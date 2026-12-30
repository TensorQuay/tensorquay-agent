# A Linux machine as a task environment: development plan

**Draft for [issue #352](https://github.com/TensorQuay/tensorquay-agent/issues/352).** The
[bare-host PRD](bare-host.md) and [65 test cases](bare-host-test-cases.md)
are the contract. This is a proposed order of work, not an accepted decision record or a test report.

An administrator connects a Linux machine once. A person chooses a workspace on it and gets an answer from the
existing runtime, working on the real files. Different workspaces can run at once. Two tasks in one workspace take
turns. A task never moves to another machine or backend when its machine is away.

## 1. What must be true before product code

Step 0 uses a disposable Linux virtual machine with its own kernel and systemd. A container is not evidence for this
step. Use test accounts and sample projects. Record the distribution, architecture, kernel, systemd version and the
observed result of each trial. Include repeatable scripts, cleanup and sanitised results in the first pull request.

| Trial | Evidence to collect | Stop and revisit the design if… |
|---|---|---|
| CPU, memory and process limits | Compare the limits requested with the limits enforced while a second workspace does steady work. Record which workload was limited and whether the other finished. | A limit is silently ignored, affects the whole machine or requires the service to run permanently as root. |
| An existing project owned by another user | Compare ownership, permissions and the owner's Git workflow before, during and after local authorisation. Both the owner and the agent must be able to edit. | The owner loses access, files change ownership unexpectedly or removal loses work. |
| Two workspaces together | Run two independent jobs with distinct files and site lists. Both must be able to use the same local port. Stop one and verify the other's result and the first job's cleanup. | Files, traffic, process lifetimes or resource accounting are shared unintentionally. |

The [trial results](../../tests/bare-host/README.md) inform [ADR-0049](../adr/ADR-0049-bare-host.md). Decide the following before acceptance:

- **Authority.** Which operations require local administration during setup and afterwards? How does the unprivileged
  service request only those operations? Define how an existing folder is identified, authorised and revoked locally.
- **Identity and transport.** Specify the machine key, one-time enrolment, certificate verification and renewal,
  revocation and the public route for the outbound connection. Keep the existing runtime routes internal. Document
  the messages, version negotiation, size limits, timeouts and error codes with their user-facing text.
- **Ownership and storage.** Define the machine, workspace binding, grants and limits in PostgreSQL. Specify which
  records survive disconnection, how tasks find their runtime state, and which files removal must never delete.
- **Policy.** Decide how installation and workspace rules combine, when a change affects existing connections and
  how the gateway identifies the right workspace on a shared link. Refuse ambiguous identity.
- **Recovery.** Define the acknowledgement point for a message or command, the reconnect window and the durable
  evidence needed to resume. If an outcome is unknown, do not repeat a command to find out whether it ran.

**Gate:** the maintainers accept the ADR after reviewing the trials. No product code before acceptance. Start step 1
from the **next feature release tag** specified in the issue, not the checkout used for planning. Recheck the runtime
link, database constraints and task page against that tag. Raise contract changes on the issue before building them.

## 2. Delivery and test ownership

Use a separate pull request for each step, splitting large steps into smaller reviews. The counts assign each case to
one step; later end-to-end checks revisit earlier behaviour. The BH numbers are planning references. Add permanent
IDs to the [test plan](../TEST-PLAN.md) with each change, before the corresponding feature code.

| Step | Cases introduced | P0 | P1 | P2 | Evidence to finish the step |
|---|---|---:|---:|---:|---|
| 0. Feasibility and ADR | None | 0 | 0 | 0 | Three trials and an accepted decision record. |
| 1. One answer | BH-02–06, BH-10, BH-11 | 6 | 1 | 0 | A real machine behind a router answers a task and writes to the intended folder. |
| 2. Workspace isolation and concurrency | BH-12–16, BH-20–32, BH-40–46 | 20 | 5 | 0 | Independent isolation checks with controls; four workspaces complete real jobs concurrently. |
| 3. Failure and recovery | BH-50–57 | 6 | 2 | 0 | Interrupted work is accounted for, no command runs twice and nothing changes backend. |
| 4. Pages and task features | BH-01, BH-08, BH-60–64, BH-70–74 | 8 | 4 | 0 | Agreed large-screen and phone sketches, then verified workflows on both. |
| 5. Operations and release | BH-07, BH-09, BH-75, BH-80–84, BH-90–94 | 8 | 4 | 1 | Removal, upgrade, rollback, compatibility, soak and user stories verified. |
| **Total** | **65** | **48** | **16** | **1** | **No cases have been marked passed by this plan.** |

### Step 1. Connect a machine without exposing an unfinished environment

- Keep the backend off by default and absent from all pages until step 2 has merged. Enforce administrator access
  on the server. Test expiry at ten minutes, reuse, interrupted setup, certificate mismatch and wrong-machine claims.
- Extend the [backend contract](../../crates/tqa-sandbox/src/backend.rs), its [specification](../../crates/tqa-sandbox/src/spec.rs)
  and [gateway dispatch](../../crates/tqa-gateway/src/manager/backend.rs). Add a migration for workspace and task
  backend choices, **not** the installation default. Audit [backend naming and placement](../../crates/tqa-gateway/src/workspaces/backend.rs):
  a catch-all that writes `docker` would mislabel the new kind.
- Reuse the runtime, its workspace mount and [file service](../adr/ADR-0030-workspace-service-link.md). Establish the
  outbound machine connection without opening a listening port on the machine. Preserve [runtime version checks](../adr/ADR-0026-runtime-protocol-revision.md).
- **[BH-11, API checkpoint](https://github.com/TensorQuay/tensorquay-agent/issues/352#issuecomment-8207983356):**
  use an authenticated client and the same public workspace, task, message and event routes the pages will use.
  On a disposable machine behind a router, create a new workspace, start a task and ask it to write a fresh marker
  and reply. Require a completed run and the expected answer. Read the marker directly from the intended folder
  on the machine, **not** through the files API. A reply alone, or a run on another backend, fails the check.
- Switch the feature off with a machine workspace already present. Verify that the server refuses both creating
  another machine workspace and starting a task in the existing one. A malformed request, a missing session or a
  hidden button does not prove this. Check that no work was queued or started on another backend.

### Step 2. Keep workspaces separate

Give each protected workspace a Linux identity, private network and filesystem view, temporary storage and enforced
resource limits. Mount only the approved project for persistent writes. Existing projects need local approval; reject
unsafe or overlapping folders and report missing mounts instead of creating empty replacements.

The [runtime token lookup](../../crates/tqa-gateway/src/runtime_tokens.rs) uses the peer address, and the
[proxy](../../crates/tqa-gateway/src/egress/proxy.rs) can identify a caller by address alone. A shared machine link
cannot supply that distinction. Verify the ADR's authenticated workspace binding for both paths. Keep the gateway
proxy as the only way out in protected mode and test policy changes on the intended workspace only.

Verify access checks, workspace leases, ordered waiting at machine capacity and team behaviour. A resource failure in
one workspace must leave the others usable. If the machine cannot enforce the limits, do not offer protected mode.

### Step 3. Distinguish a failed send from a lost connection

| Event | Required outcome |
|---|---|
| Machine offline before submission | Keep the draft, name the machine and show when it went offline. Only an explicit retry sends it. |
| Link lost for 20 seconds during a reply or command | Resume the accepted run. Compare the event sequence and a durable work result to detect omissions or duplicates. |
| Link lost past the agreed window | Mark the run interrupted without replaying the command or falling back to Docker. |
| Machine or gateway restarts with three agents active | Test each restart separately. The machine service returns and tasks accept their next message; gateway recovery preserves in-flight work. |
| Disk full or clock wrong by an hour | Preserve valid state and report the specific problem if it prevents progress. |

### Step 4. Make authority and mode visible

Agree sketches on the issue before implementing the connection page, workspace grants and limits, task picker, task
list and task page. Show the machine, workspace and mode. Include certificate renewal and retry states.

- **Kept to this workspace** is the default mode on a connected machine. Show the approved folder and site policy.
- **The whole machine** requires local permission first and administrator enablement second. Show a lasting amber
  warning, including on phones, that Linux user rights apply and the site list does not. Revocation stops current work
  and prevents new starts. There is no intermediate mode.

Repeat BH-11 on large and phone screens, from creating a workspace through the reply and the independent file
check. **BH-11 is one P0 case and stays open until both the API and page checkpoints pass.** Repeat BH-50 on a
phone: the unsent text survives disconnection and reconnection, and only an explicit retry sends it.

Compare files, transfers, Changes, attachments, continuation, compaction,
overnight watchers, connectors and site credentials with Docker. Keep service credentials off the machine and leave
its trust store unchanged. Do not offer Desktop, task copying or moves between machines. Explain unavailable skills.

### Step 5. Prove installation, removal and release readiness

- Run setup and isolation checks across Debian 12 and 13, Ubuntu 22.04 and 24.04, Rocky 9 and Fedora on x86-64 and
  ARM. Publish verified combinations and explicit exclusions. Missing prerequisites must stop setup before changes.
- Exercise disconnect and uninstall. Compare the workspace file inventory and contents before and after removal.
  Verify managed processes, users, services and networks are gone. Check both GPU permission states where available.
- Upgrade from the previous release with active Docker and microVM tasks, verify connected machine updates, then
  restore from the backup. Run both existing backend suites on the same build. Run Docker, Firecracker and two
  connected machines together for 24 hours, recording resource trends and accounting for every job.
- Walk through the five stories on large and phone screens: an existing build project, three users for an hour,
  a remote VM restart, a real model respecting workspace boundaries, and a newcomer using only the guide. Measure
  from the single setup command to the first answer: **under five minutes**.
- Update the guides with prerequisites, updates, removal, recovery and limits. A shared kernel is not a microVM;
  protected workspaces must never join the Docker group. GPU memory is shared. Explain the authority granted to the
  installation and recommend Docker or a microVM for untrusted work.

## 3. Evidence and release decision

Each pull request pairs the failing observation before the change with the passing observation afterwards. Record
case ID, build, distribution, architecture, machine role, result and omissions. Use no real host identifiers, secrets
or user data. For each isolation case, the unrestricted control must demonstrate the behaviour the protection blocks;
a control that fails is inconclusive. Maintainers independently repeat the security checks and user stories.

Require all P0 and P1 cases on two machines with their own kernels: one local and one remote behind a router. P0
cannot be waived. Record any explicit Product Owner exception for P1; the only P2 case is GPU access. Release also
requires independent security review, measured onboarding, both existing backend suites and a rehearsed rollback.
