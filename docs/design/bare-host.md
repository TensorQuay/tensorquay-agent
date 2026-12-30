# Your own machine as an environment (bare host)

Status: requested by the Product Owner on 30 Dec 2026, for 18.8.0 or the release in which it is ready. No product code yet. The cases that
prove it are in [bare-host-test-cases.md](bare-host-test-cases.md).

## The request

Tasks run in Docker containers or in microVMs. Advanced users also want a third kind of environment, the machine itself:

1. Any Linux machine, local or remote, physical or virtual.
2. On it a workspace is named, and the installation's rules (the network's and others) hold for that workspace.
3. One machine carries several agents, each in its own workspace.

## Who needs it

| Person | What they want | Why a container or a microVM isn't enough |
|---|---|---|
| Developer | The agent works in the real project folder on the build server | Tools, caches and licences are there already |
| Operations | The agent looks after a virtual machine in the office or in a cloud | The work is that machine |
| Data team | The agent uses the machine's GPU and large local data | Nothing to copy, nothing to pass through |

It isn't for running code that nobody trusts. That stays in Docker or a microVM, and the page says so.

## How it works for people

1. **Connect, once for each machine.** Settings, Environments, "Connect a machine" shows one command with a one-time code, good for 10
   minutes. The person runs it on that machine with `sudo`. The machine then appears on the page by itself.
2. **Add workspaces.** On the page: a name, and a new folder is made under `/srv/tensorquay/`. For a folder that exists already, the page
   shows a command to run on the machine: the machine's administrator allows the folder, not the web page.
3. **Set the rules for each workspace:** allowed sites, processor, memory, number of processes, GPU or not, and who may use it.
4. **Use it.** A new task offers "Build server / shop". The task's page always names the machine, the workspace and the mode.
5. **Several at once.** Tasks in different workspaces run at the same time. Two tasks in one workspace take turns, as today.
6. **Disconnect** on the page, or with one command on the machine. The person's files are never deleted.

## The two modes

| | Kept to this workspace (default) | The whole machine |
|---|---|---|
| Writes | Only in its folder and a temporary folder of its own | Wherever its Linux user may |
| Reads | Its folder, the installed programs, folders added as read-only | Whatever its Linux user may |
| Network | Only the sites on its list, through the gateway's proxy | No limit; the list does not hold here |
| Other workspaces | Can't read, change or stop them | Reaches what its Linux user can |
| Switched on by | An administrator, on the page | Allowed on the machine with `sudo` first, then by an administrator on the page |
| Shown | A quiet line: "Kept to /srv/tensorquay/shop" | A lasting warning: "Works on the whole machine" |

There is no third, half-safe mode. Where a machine can't hold the limits, "Kept" isn't offered, and the page says what is missing.

## What was tried (30 Dec 2026)

By hand, on Ubuntu 24.04 with a current kernel; not a test of this repository.

| Try | Result | So |
|---|---|---|
| Landlock rules for files and ports plus a seccomp filter, without root | Files, foreign processes, UDP and raw packets were held. **One gap:** Landlock allows a port number, not an address, so any address was reached on the proxy's port number | Not enough alone for the network |
| Address rules of a user's own systemd scope, without root | No effect | Not usable |
| A network namespace without root (bubblewrap) | Refused: the distribution restricts user namespaces | The set-up needs `sudo` once |
| An own Linux user and an own network namespace for each of two workspaces, made as root in a test container | Each reached only the proxy on its own loopback; no other address by TCP or UDP. Neither could read, write or stop the other. Both could listen on port 8080 | **The proposed way** |

Not tried, so not promised: a real second machine, systemd's own limits, a folder that belongs to another user, a GPU, other distributions.

## Proposed design

- **A small service on the machine** calls the installation over HTTPS and keeps that one line open. Nothing listens for the outside on the
  machine, and it works behind a router. No SSH keys are kept.
- **Identity.** The machine makes its own key pair, and the installation keeps the public half only. The machine remembers the
  installation's certificate and refuses another one.
- **Each workspace** has its own Linux user, network namespace, view of the files, and limits for processor, memory and processes. systemd
  enforces them; the service itself runs without root after the set-up.
- **The agent's runtime is the existing one.** Its folder is also mounted at `/workspace` in its own view, so tools, history, files and
  changes keep working. The gateway asks it for files over the link, as it does with microVMs (ADR-0030).
- **The only way out** of a workspace's network is the gateway's proxy, with today's rules, refusal words and records (ADR-0035).
- **In the gateway:** a third backend beside Docker and Firecracker; tables for machines and workspaces; a line that may speak only for its
  own machine's workspaces.
- **A task never changes its kind by itself.** Where the machine is away, the task isn't started elsewhere.

## What to know about the code

Read on `main` on 30 Dec 2026.

- **The contract** a backend fulfils is the trait `SandboxBackend` in `crates/tqa-sandbox/src/backend.rs`, with `SandboxSpec` in `spec.rs`.
  The SBX-C and SEC rows of the TEST-PLAN are its shared suites. ADR-0006 shows how the second backend came in.
- **Two kinds are written down in the database:** the checks in migrations `0004_conversations.sql` and `0112_workspace_backend.sql` name
  `docker` and `firecracker` only. A new migration widens them.
- **A runtime is known by its token and its address** (`crates/tqa-gateway/src/runtime_tokens.rs`), and the proxy knows a program without a
  token by its address alone (`identify` in `src/egress/proxy.rs`). Several workspaces behind one line would share an address. Their identity
  has to come from the authenticated line, and one that can't be told must be refused, as today.
- **The runtime's routes are on an internal listener** that is never published (ADR-0015, ADR-0021). The machine's line needs a public route
  of its own. That is the most sensitive part of the change.
- **`/workspace` is a fixed path** in about a dozen places of the runtime, the tools and the history. A mount in the workspace's own view
  avoids changing them.
- **The runtime is linked against glibc** and built on Debian 12. Older distributions need another build, for example a static one.
- **The install's certificate authority** reaches programs through files in the state directory and variables
  (`crates/tqa-runtime/src/install_ca.rs`). The machine's own trust store must not be changed.

## When something goes wrong

| What | What the person sees |
|---|---|
| The machine is off as a message is sent | "Not sent. Build server isn't connected (since 14:02)." The text is kept, with Send again. Nothing tries by itself |
| The line is cut during work | The task says that it waits for the machine. Back in time, it goes on. Else it ends as interrupted, and nothing is run twice |
| The machine restarts | Its service comes back by itself, and each task answers its next message |
| The service is too old for the installation | "Needs an update", with the one command |
| A site is refused | Today's words, with the workspace's name |
| The disk is full, or the memory's limit is reached | Said plainly, for that workspace only |

## What can't be held

The page and the guide say it as plainly:

- All workspaces share the machine's kernel. A flaw in it can break the separation; a microVM is stronger.
- Membership in the `docker` group is as good as root. A kept workspace never gets it.
- A GPU is shared: one agent can fill its memory.
- Whoever controls the installation can run agents on every connected machine. So the machine's own administrator decides which folders and
  modes are allowed.

## In the first version, and not

**In:** Linux with systemd, x86-64 and ARM; both modes; several workspaces; files, changes, uploads, watchers, agent teams, connectors; a GPU
as an option.

**Not yet:** Windows and macOS; the Desktop on a host; copying a task into another workspace; moving a task between machines; a host as the
default environment. Where skills can't be offered yet, the page says so.

## Done means

1. All P0 and P1 cases are green on two real machines, one local and one remote behind a router.
2. Each break-out case also ran without the limits and succeeded there, so that the case can really see a break-out.
3. Somebody who has never seen it connects a machine and gets a first answer in under 5 minutes with one command: measured.
4. Docker and microVM tasks behave as before: their suites are green on the same build.
5. The security parts were reviewed independently, and the upgrade and the way back were played.

## Settled, unless a better way is shown

1. "Kept to this workspace" needs `sudo` once on the machine. Without it the network rule has the gap named above.
2. An existing folder is allowed on the machine itself, never from the web page.
3. A message to a machine that is off isn't sent later by itself.
4. "The whole machine" is allowed twice: on the machine and on the page.
