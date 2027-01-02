# TensorQuay Agent: Development Plan

Status: **v0.8** (12 Nov 2026): v0.7 (7 Nov 2026) with where each phase stands and what comes next brought to release 17.4.1 (§4a, §4b), and a note where a phase's text was overtaken later (Phases 3 and 4); §4a and §4b brought to release 18.2.1 on 27 Nov 2026, and to 18.3.4 on 4 Dec 2026. **v0.8 approved by the Product Owner on 12 Nov 2026 (MS0).** This is the phase-by-phase half of the development
plan; the design half is [ARCHITECTURE](ARCHITECTURE.md). Requirements: [PRD](PRD.md). Tests: [TEST-PLAN](TEST-PLAN.md).
Rules: [DEV-GUIDELINES](DEV-GUIDELINES.md). v0.2 replaces the layer-by-layer phases of v0.1 with a **walking
skeleton first, then vertical iterations**: something runs end to end in the browser within the first weeks, and
every later phase adds one capability across all layers and ends in a demo.

## 1. How we work
- **Walking skeleton first.** Phase 1 builds the thinnest path from the agent loop through tools, the runtime in a
  Docker container, the gateway and the web transcript. It is small, but it is real: real protocol, real
  persistence, real sandbox, real relay. Everything after it is an iteration on a running product.
- **One capability per phase, across all layers.** A phase adds one thing (robustness, safety, team, local-model
  quality, extensions, channels, microVMs) from the core to the UI, with its tests, and ends with a demo the
  Product Owner can click through.
- **Design, then tests, then code, per phase.** Each phase starts with the contracts it touches and the TEST-PLAN
  cases it must pass; the technical lead accepts against those tests and the demo, not against a slide.
- **Never skip the foundations that are expensive to retrofit.** Even the skeleton has: the event log as the source
  of truth, sequence numbers on every frame, path confinement, secrets outside the sandbox, the relay. Everything
  else can be added later; those cannot.
- **Lean.** Build the smallest thing that passes the tests. Prefer a maintained permissive dependency to a rewrite;
  prefer deleting a feature to keeping one nobody asked for (PRD §6 non-goals).
- **Independent implementation.** Public designs are studied and cited; code is written from our contracts
  (DEV-GUIDELINES §2.5).
- **Fakes first.** The fake provider, fake sandbox backend, fake relay, fake clock and the fake model server are
  built in Phase 0 so every phase tests deterministically without a GPU, and Docker is needed only for integration.
- **One protocol, grown additively.** Protocol v1 starts with the frames the skeleton needs; later phases add frames
  and never change existing ones.
- **Docker is the default path; Firecracker is a backend.** Nothing before Phase 8 assumes a microVM; Phase 8 adds
  one behind the same interface and the same suites. It can be pulled earlier if host risk needs retiring sooner.
- **Report at every phase** with a demo and a short evaluation report in `docs/evals/` (§8).

## 2. Software stack
Exact versions are pinned in `rust-toolchain.toml`, `Cargo.lock`, `web/package.json` and lockfiles at Phase 0 and
recorded in every release. Major lines:

| Area | Choice | Why |
|---|---|---|
| Harness, runtime, gateway | Rust stable; `tokio`, `axum`, `serde`, `schemars`, `reqwest`, `tracing`, `thiserror`, `proptest` | One toolchain across the project; shared protocol types; small static binaries for the sandbox image |
| Database | PostgreSQL; `sqlx` with compile-time checked queries; forward-only migrations | One engine (PRD §12 decision 2) |
| Docker backend | `bollard` (Docker Engine API) | Maintained, async, no shelling out |
| Storage | The host's local disk under `storage.root`: workspace directories or block images, blobs | Fast file I/O for the agent; no object storage |
| Secrets | The built-in store (ADR-0033): AEAD in PostgreSQL, install key outside the database | One store, nothing extra to install or license |
| Firecracker backend | Firecracker (pinned; each VM in its own rootless container, no jailer: ADR-0006), a pinned guest kernel, `nftables` rules, tap devices | Production isolation on Linux KVM hosts |
| Web | Node 24 LTS with pnpm pinned through corepack, Next.js (App Router), React, TypeScript, Tailwind, TanStack Query, Vitest, Playwright; no component library | Team standard; generated protocol types |
| Images | Multi-stage Dockerfiles; `tqa-runtime:{base,workstation}`; rootfs export to ext4 for Firecracker | One artefact per mode, same digest lineage |
| CI | Hosted Linux runners for tiers 1–2; a self-hosted Linux KVM runner for tier 3; scheduled tier 4 | DEV-GUIDELINES §6 |
| Tooling | `cargo-nextest`, `cargo-llvm-cov`, `cargo-deny`, a secrets scanner, `tools/git-guard.py` | Gates G-01…G-10 |

## 3. Repository layout
```text
crates/
  tqa-types/      tqa-llm/       tqa-context/   tqa-tools/     tqa-prompt/    tqa-core/
  tqa-runtime/    tqa-sandbox/   tqa-gateway/   tqa-testkit/ (fakes, fixtures, fake model server, protocol test client)
web/              Next.js application
brand/            logo, wordmark and fonts with their licences (read-only source for the web build)
images/           runtime image Dockerfiles, rootfs build script, pinned kernel manifest
deploy/           compose/ (docker mode), firecracker/ (host setup script and checks)
docs/             PRD, ARCHITECTURE, DEV-PLAN, TEST-PLAN, DEV-GUIDELINES, adr/, evals/, admin/, protocol/
tools/            git guardrails, gate scripts
tests/            cross-crate integration, e2e task sets, performance and soak harnesses
```

## 4. Phases
Estimates assume one senior full-stack engineer using coding agents under review, plus technical-lead acceptance.
Each phase lists: goal, what is built, the demo, and the tests it must pass (its gate in TEST-PLAN §17).

### Phase 0: foundation (about 1 week)
Goal: an empty but fully gated repository, the first protocol frames, and the fakes.
1. Cargo workspace with all crates as empty libraries; `web/` scaffold; `rust-toolchain.toml`; `deny.toml`.
2. Guardrails: `.gitignore`, `AGENTS.md`, hooks, `tools/git-guard.py`; CI with gates G-01…G-10 green on the empty tree.
3. `tqa-types`: the skeleton subset of protocol v1 (`session.init`, `user.message`, `run.cancel`, `session.ready`,
   `event`, `error`; events `run.*`, `step.started`, `text.delta`, `reasoning.delta`, `tool.*`, `sandbox.state`),
   JSON Schema export, web type generation. PROTO-C-001/002, PROTO-U-003, PROTO-U-007.
4. `tqa-testkit`: `FakeProvider`, the fake OpenAI-compatible model server (`FakeModelServer`), `FakeGateway` (the
   runtime link and a streaming relay over the fake model server), `FakeClock`, the protocol test client, fixture task
   repositories; the fake sandbox backend is `tqa-sandbox`'s `FakeSandboxBackend`.
5. ADR-0001 (loop in the sandbox with a relay), ADR-0002 (Rust gateway), ADR-0003 (PostgreSQL), ADR-0005 (sequence
   numbers). `THIRD-PARTY-NOTICES.md`; admin guide and protocol reference skeletons.
Gate 0: CI green; the skeleton protocol subset published; PO approval of the documents (milestone MS0).

### Phase 1: walking skeleton (2–3 weeks)
Goal: **see an agent run end to end in the browser** on Docker mode (milestone MS1).
What is built, thinnest version of each:
1. `tqa-llm`: `openai_chat` with SSE streaming; retry with back-off; the route registry.
2. `tqa-context` and `tqa-prompt`: the message model, the write-ahead log, the projection and the resume point, the
   window with fixed slots, tool-result caps and spill, the system prompt and instruction files.
3. `tqa-core`: the native tool-call loop emitting the full event set (§5.5) from day one; a step budget; cancel.
4. `tqa-tools`: paged `read_file`, `write_file`, `edit_file`, `glob`, `grep`, `shell`, with path confinement, bounded
   output and the permission floor. No approvals yet: `ask` is answered as a denial with a clear message.
5. `tqa-runtime`: the outbound WebSocket link, `session.config`, the run supervisor with heartbeats; the
   `tqa-runtime:base` image.
6. `tqa-sandbox`: the hardened `docker` backend on an internal network, one container per conversation, the workspace
   and state directories bind-mounted from `storage.root`, the token file.
7. `tqa-gateway`: bootstrap admin login; conversations; event persistence in PostgreSQL; runtime tokens per sandbox;
   the runtime link; the server-sent event stream per conversation and the action POSTs; the sandbox manager; the
   transparent relay with the `builtin` secret store; `deploy/compose/docker.yml` with the gateway on the sandbox
   network.
8. Gates: G-09 (documentation links and test IDs) and a secrets scanner in G-10, so every tier-1 gate is real.
9. `web/`: login, conversation list, new conversation (a new empty workspace), the transcript with streaming
   text and reasoning, tool cards with output, cancel; assistant text rendered as Markdown and a transcript that
   follows new content (added after the Product Owner's first hands-on session); works over plain HTTP on a LAN
   address, not only on a secure origin.
Demo: sign in, start a conversation, ask the agent to create a small project and then change it, watch the tool cards,
see the files in the workspace directory on the host. The web pages reach the browser through the gateway (ADR-0022).
Gate 1 (TEST-PLAN §17): the skeleton subset of P0 tests and WEB-E2E-004 with the fake model server; PERF-001
baseline recorded.

### Phase 2: robustness (about 2 weeks)
Goal: the skeleton survives everything that happens in real use.
1. Reconnect with exact replay by `Last-Event-ID`; runtime link redial with buffered frames; history over HTTP then
   live.
2. Resume from the journal after a runtime or sandbox death; `run.resumed`.
3. Retry with back-off and jitter; stream-cut retry; iteration, output and wall-clock budgets; repeated-failure and
   no-progress detection; cancellation at every await.
4. Activeness by lifecycle events, heartbeats, the reaper (idle, lifetime, dead agent, parking), start-up
   reconciliation, graceful shutdown of gateway and runtime.
5. Admission for limited hosts: the resource budget and slots, per-user cap, eviction of idle warm sandboxes, the
   fair queue with the position streamed to the UI, the keep-alive pin, laptop defaults; sleeping, waking and queued
   states in the transcript header. ADR-0016.
6. Environments (ARCHITECTURE §4.7, added 23 Sep 2026 at the Product Owner's request): the Workstation image
   (`tqa-runtime:workstation`: coding toolchains, headless Chromium with Playwright, common CLI tools) as the default,
   the Minimal image, the template registry, declared capabilities in `session.config` and tool registration by
   capability, `environment.changed`, switching while idle, and the environment picker in the conversation bar.
Demo: kill the sandbox mid-run, close the browser mid-run, restart the gateway; the run finishes and the transcript
is complete. Gate 2.

### Phase 3: safety (about 2 weeks)
Goal: the boundary holds before more than one person uses it.
1. Permission policies and rules; the permission broker; prepared-action bindings; the approval prompt in the UI.
2. Egress allow-list with the policy proxy; workspaces created from a git URL, cloned inside the first sandbox through
   the proxy; the security suite against the hardening shipped in Phase 1; log redaction; opaque validated workspace
   ids.
3. The security suite in Docker mode. ADR-0004, ADR-0008.
Demo: a repository README tells the agent to send secrets to an external host; the attempt is blocked and visible;
a command outside the policy asks for approval in the browser (builtin file tools never leave the workspace,
whatever the decision). Gate 3.

*Overtaken since (29 Sep and 2 Oct 2026):* the permission policy, the broker and the approval prompt were removed in
Phase 9 (item 4 there, ADR-0035), and a workspace from a git URL went with the git-specific parts (PRD §12 item 22).

### Phase 4: team (2–3 weeks)
Goal: more than one person on one box (milestone MS2 with Phase 5).
1. Users, roles, invitations, personal API tokens, API parity contract test.
2. Workspaces as entities: ownership, isolation, the write lease with `wait` and `refuse`, fork, sharing,
   quota and retention; the workspaces page and the workspace picker in the conversation bar.
3. Files and diff panel; push branch; settings; admin basics (models, secrets, egress, limits, usage).
4. Attachments: attach or drop files in the composer, stored in the workspace and passed to the agent (FR-36).
5. Languages: all product text through catalogues, ten languages, community contribution guide (FR-35); the account
   menu moves to the bottom of the sidebar (UI-GUIDELINES §7).
Demo: two users; one shares a workspace; the second's run waits for the lease, then forks and runs in parallel;
both push branches. Gate 4.

*Overtaken since (30 Sep 2026):* "push branch" went with the `git_push` tool; a push is plain `git` with the person's
key (PRD FR-19, ADR-0037 §7).

### Phase 5: local-model quality (2–3 weeks)
Goal: good behaviour on open models with small windows, measured.
1. Structured compaction with pinned items; dedupe by content hash; run notes memory; per-route cap tuning.
   Image input: a `vision` route capability (verified by the route test); images go natively to vision routes (FR-36).
2. The text-protocol fallback executor and grammar; `openai_responses` and `anthropic_messages` providers; per-route
   registry tuning; `fetch_url`; the optional `apply_patch` preset if E2E results favour it for a model. (Paged
   `read_file`, `grep` and gitignore-aware `glob` moved to Phase 1, because read and search efficiency decides how
   far a small context window goes.)
3. The E2E task set on the TensorQuay box with a real local model; failure classification; the fallback measurement.
   ADR-0007, ADR-0009.
Demo: a 50-turn task on a local model completes with a visible compaction and no loss of the task statement. Gate 5.

### Phase 6: extensions (2–3 weeks)
Goal: everything beyond the core arrives by configuration.
1. MCP over stdio inside the sandbox; the MCP proxy for connectors; the connector registry. (An external vault
   backend was dropped: ADR-0033.)
2. Agent profiles: schema, CRUD, the picker, profile-scoped tools and connectors; custom sandbox templates derived
   from Workstation or Minimal and registered by digest (the registry itself arrives in Phase 2).
3. Admin pages for connectors, templates and profiles; `tools/ext-check` conformance runners; the catalogue skeleton.
   ADR-0011, ADR-0012.
Demo: an admin registers an issue-tracker MCP server with a credential in the vault; a user creates a profile that
uses it; the agent files an issue; the credential appears nowhere in the sandbox. Gate 6.

### Phase 7: channels (1–2 weeks)
Goal: agents and humans communicate through a shared forum (milestone MS3 with Phase 6).
1. The channel entity and message schema; the four tools; atomic claims; `human` and `majority` decision rules.
2. The channel page with live updates, voting and veto. ADR-0014.
Demo: two agents on one channel propose two approaches; a human votes; the decision is posted; the winning agent
claims the task and reports. Gate 7.

### Phase 8: Firecracker backend (3–5 weeks; Linux KVM host required; milestone MS4)
1. Rootfs pipeline (OCI image to ext4), pinned guest kernel, digest manifest; host preflight and setup script.
2. The backend: jailer, tap networking and per-VM rules, block devices (rootfs, workspace image, tmpfs), boot to
   ready, destroy, list, reconciliation; the dead-agent path; resume in a new VM.
3. The same SBX-C and SEC suites on Firecracker; PERF-011; the self-hosted KVM runner and gate G-13. Snapshot restore
   as a stretch; ADR-0006.
Demo: the same product, same UI, on microVMs; a VM killed mid-run resumes in a new one. Gate 8.

### Phase 9: release hardening and v1.0 (2–4 weeks; milestone MS5)
1. The decision-engine seam (`DecisionEngine`, `ModelDecides`, the `decision/v1` types and fake) and the external
   adapter; the with-versus-without measurement. ADR-0013. An optional per-engine budget (calls and tokens, an
   administrator's setting, off by default) comes with the external adapter; until then engine use is metered as
   usage rows and bounded by the owner's relay rate (ADR-0013 amendment, point 3).
2. Soak and chaos; the full security set; dependency audit; agent waves on the TensorQuay box; the comparison with the
   open reference product.
3. Documentation: install guides, admin guide, protocol and API references, extension guide, catalogue; OpenAPI;
   release pipeline with digests and SBOM; public-content audit of the whole tree.
4. **Guardrails at the network boundary (PO, 29 Sep 2026; PRD §6 Guardrails, FR-10 superseded).** After candidate 7:
   remove the per-call permission policy (allow, deny and ask rules, the permission broker's approvals, parking while
   waiting for approval and its limit, the approval UI and API, and the human floor on the agent's git push). Inside
   the sandbox the agent works freely. The guardrail is the network allow-list (egress and ingress, sites and ports),
   and every blocked connection tells the agent which host and port were refused. Git hosts, APIs and connectors apply
   their own permissions; credentials stay in the gateway. An ADR records what is removed, the upgrade path for stored
   rules, the security analysis and the tests that go or change (SEC-003, RT-I-016, SEC-019 and others); M7 is
   restated to match.
Gate 9: PRD metrics M1–M8 met or explicitly waived; all P1 tests pass; PO sign-off.

### Phase 10 (v1.1 outline): agent teams (3–4 weeks)
A lead and its members (helpers), as decided on 2 Oct 2026 (PRD §12 item 20, ADR-0034). Built now, test-first, slice
by slice, behind the install switch `[agent_teams] enabled` (off by default), and merged into the development branch
behind it; the internal releases then in testing keep first call on testing time. Each slice comes with its tests:
1. **Roles and delivery.** `agent_teams` and `agent_team_members`; roles stored at start and checked on every route;
   the agent-team channel kind with addressed messages and per-reader last-read seqs; a send stored or refused with a
   reason, against the S1 contract in ADR-0034 (GW-U-069, GW-U-125, GW-U-126, GW-I-109's delivery
   cases, GW-I-195, PROTO-U-023, SEC-038).
2. **Starting members.** `start_member` with the fixed frame and the lead's settings, `own_copy` and `my_files`; the
   limits as `[agent_teams]` keys in `gateway.toml`, the member cap below the slots (refused with `member_limit`);
   depth 1 (GW-U-128, GW-I-106, SEC-037).
3. **Tools by role, waits and waking.** The member's two tools and the lead's ten in the runtime, with `start_member`
   alone until a task leads; waits of at most 30 s that answer at once with `yield_slot` or `yield_files`, and a
   result that tells the model to end its turn. With them comes the wake: a message for a conversation whose run isn't
   active queues one run on it, through admission, and several messages that arrive meanwhile make one wake. So a
   helper that ends its turn is always woken by its next message, and the no-deadlock case can be run end to end
   (TOOL-U-037, GW-I-109's waking cases, GW-I-196).
4. **Liveness.** The reconciler loop: idle, stuck and failed notices to the lead, `stop_member`, the idle stop and the
   deadline; and `read_helper`, the lead's read of a helper's transcript (GW-I-111, GW-I-197).
5. **Files and budget.** Handing files back with a report and `take_files` on both backends; the budget at the relay
   (GW-I-110, GW-I-107, SEC-039).
6. **Stopping and the web.** `done` with the optional acceptance check, Stop, the end note, deleting a lead's task
   with its helpers and their copies; helpers grouped under the lead in the task list and the team panel on the
   lead's page; the team limits as the administrator's runtime settings, with their page (GW-I-108, GW-I-198,
   WEB-E2E-024). With the labels in the app's copy, the guide texts waiting in `docs/planned/` move into the user and
   administrator's guides, and the guides' copy check covers them.
7. **End to end and the evaluation.** E2E-AGENTS-020; then, before v1.1 ships, the evaluation (proposal J, taken):
   about 20 representative team tasks (research, report, code) with judged results, a single agent against an agent
   team at the same token budget, written up in `docs/evals/`.


### Phase 11 (after v1.0 outline): computer use
A `desktop` capability on the Workstation template (display server, screenshot and input tools for the agent), a live
Screen panel in the conversation page; the switch to a desktop environment stays the person's, in the environment
picker (ARCHITECTURE §4.7; the agent's one-click suggestion was dropped on 10 Oct 2026, ADR-0039 §8). Needs its own security review (what a desktop session may reach).
Status (8 Oct 2026): complete for the release after v1.0 (shipped in 17.0), not in the v1.0 candidate. The runtime half of the screen bridge and
Sign out everywhere are built; the panel's review fixes are in; the security review's threats each map to a test, and
the gaps found on 8 Oct are filled (another person, a share holder and an administrator refused the screen and its
records; a sandbox's bridge reaching only its own task; the secret search in a Desktop sandbox; a share holder's and a
fork's desktop each a sandbox of their own). What remains runs on the stack once that release is merged: the Desktop suite, the
security tests that need a Desktop sandbox (SEC-057, SEC-058, the Desktop secret search, the live sign-in), the page
pass on the review stack (which gets the Desktop with one Desktop at once) and the lead's live check.

### Phase 12 (dropped): swarms
**Dropped (the product owner, 17 Nov 2026):** agent teams with rounds carry a goal (§4b), and ADR-0038 is withdrawn.
The outline below stays for its history.

One goal across a person's own agent teams, designed in ADR-0038 (PRD §12 item 21): agent teams coordinated one level
up by a coordinator task, through the same addressed delivery (ARCHITECTURE §16.4). Scope, set on 2 Oct 2026, with a Pause goal button and the word "Coordinator": one person's own teams only; each part
of a goal becomes a new lead task from an agent profile the person picks (their own or one an administrator shared);
no publishing and no sharing between people. Where its messages are seen (ARCHITECTURE §16.4, UI-GUIDELINES §13c):
- a goal page with the parts, the budget and time, a row per team, and the coordinator's conversation with every lead,
  filterable by team, where the person can type to the coordinator;
- each lead's page with its goal messages as quiet lines;
- the task list with the goal as one item, its teams under it and their helpers under those.

It is one stored log per goal, deleted with the goal. It starts with its contract and tests, written before code, as
Phase 10 did: E2E-SWARM-009 and E2E-SWARM-017 are its end-to-end rows, and the gateway and tool rows are numbered
then.

## 4a. Where each phase stands (20 Dec 2026)
**Release 17.0** (3 Nov 2026) is the initial release and carries Phases 0 to 11. The releases since are 17.1 (7 Nov),
17.2 and 17.3 (8 Nov), 17.4.0 (10 Nov), 17.4.1 (12 Nov), 18.0.0 (17 Nov), 18.0.1 (18 Nov), 18.0.2 (19 Nov), 18.1.0 and
18.1.1 (20 Nov), 18.2.0 (23 Nov), 18.2.1 (27 Nov), 18.2.2 (28 Nov), 18.3.0 and 18.3.1 (1 Dec), 18.3.2 and 18.3.3 (2
Dec), 18.3.4 (4 Dec), 18.4.0 (12 Dec), 18.4.1 (12 Dec), 18.4.2 (13 Dec), 18.5.0 (17 Dec) and 18.5.1 (20 Dec); the
[CHANGELOG](../CHANGELOG.md) says what each changed (§7). The builds before 17.0 were internal, the v1.0 candidate of
October among them. A gate counts as reached only by its evaluation report in `docs/evals/` ([the
list](evals/README.md)); the build names those pages use are explained in
[TEST-PLAN](TEST-PLAN.md#build-names-and-ids).

| Phase | Built | Gate |
|---|---|---|
| 0 Foundation | yes | reached (12 Nov 2026): technical criteria met on 12 Oct 2026, and the product owner approved the four documents (MS0) on 12 Nov 2026 ([gate-0.md](evals/gate-0.md)) |
| 1 Walking skeleton | yes | reached (12 Oct 2026) ([gate-1.md](evals/gate-1.md)) |
| 2 Robustness | yes | reached (12 Nov 2026): the one condition of 12 Oct, a soak that completes every end-of-run check, was met by cycle 17's 24-hour soak of 1 to 2 Nov 2026 ([gate-2.md](evals/gate-2.md)) |
| 3 Safety | yes | reached (12 Oct 2026), Docker mode ([gate-3.md](evals/gate-3.md)) |
| 4 Team | yes | reached (28 Sep 2026) ([gate-4.md](evals/gate-4.md)) |
| 5 Local-model quality | yes | reached (11 Oct 2026) ([gate-5.md](evals/gate-5.md)) |
| 6 Extensions | yes | reached (27 Sep 2026) ([gate-6.md](evals/gate-6.md)) |
| 7 Channels | yes | reached (8 Oct 2026) ([gate-7.md](evals/gate-7.md)) |
| 8 Firecracker | yes | reached (11 Oct 2026); PERF-012's microVM half waived by the product owner, and met since 18.4.0 ([measurements](help/measurements.md#the-disk-inside-a-task)) ([gate-8.md](evals/gate-8.md)) |
| 9 Release hardening | yes | reached (11 Oct 2026), with the same waiver, no longer needed since 18.4.0 ([gate-9.md](evals/gate-9.md)) |
| 10 Agent teams (v1.1) | yes, in 17.0; rounds in 18.1; experimental, off by default | reached (27 Nov 2026) on 18.2.1's evidence: a 24-hour soak with agent teams in its mix; one agent against a team, again on rounds, shows no gain for the cost, so teams stay experimental ([gate-10.md](evals/gate-10.md)) |
| 11 Computer use | yes, in 17.0 | reached (27 Nov 2026) on 18.2.1's evidence: the same soak with Desktop tasks in its mix, the Desktop suites, and the product owner's real use ([gate-11.md](evals/gate-11.md)) |
| 12 Swarms | no | dropped (product owner, 17 Nov 2026); agent teams with rounds carry a goal |

## 4b. What comes next (25 Dec 2026)
**Done since 4 Dec 2026:** 18.7.0 (2 Jan 2027): a task can go back to an earlier point, the agent's answers show their pictures and
files, and very long tasks start from their last summary. 18.7.1 (3 Jan 2027), a fix release: an agent with nothing to say no longer
ends as failed, a team's helpers start also when their files change meanwhile, and a busy or silent model server is waited for with
a limit. 18.6.7 (1 Jan 2027), a fix release: what a team's helper waits for, and watchers ended by an administrator's
Stop or a changed environment. 18.6.6 (30 Dec), a small fix release: a task in a microVM is no longer switched to a Desktop, which can't
start there. 18.6.5 (29 Dec), a fix release after every function was listed and tried: watchers' reports, connectors'
calls, large copies, what a run changed, and typing Chinese, Japanese and Korean. 18.6.4 (27 Dec), a small fix release: a long task with a long first message no longer gets stuck
after a summary, and the agent finds a file by its name alone. 18.6.3 (27 Dec), a fix release: a long task needs less
memory and no longer gets stuck on a text that is too long for its model, the page says why a model or an
environment failed, and signing out or taking access away holds on every open page. 18.6.2 (26 Dec), a fix release: a long task no longer forgets a message, and one that did gets it
back. 18.6.1 (26 Dec): a model that hears gets voice messages itself, a watcher runs until it is
stopped, and tasks, Desktops and open pages find their way back after a cut line or a restart. 18.6.0 (25 Dec): a thinking level for each task, passwords people change and
reset themselves, times on a task's page, and one block for waiting messages. 18.5.2 (21 Dec), a fix release: a model
route's page keeps every setting. 18.5.1 (20 Dec), a fix release: a Desktop someone takes over stays theirs until they hand it
back, taking access away stops that person's agents at once, the gateway always starts again however many tasks want to
go on, and what a person asks for goes on when they leave the page. 18.5.0 (17 Dec): a task can wait for something and
wake itself (watchers), and a person's tasks can message each other, with files (ADR-0042). 18.4.2 (13 Dec): a Desktop
task's messages no longer wait 15 seconds once its agent has started a browser of its own. 18.4.1 (12 Dec): a command
the agent runs can take 2 minutes, or up to 10 when it asks, and keeps what it printed if it is stopped; Workstation by
default on a new installation; an install that stops says why; previews fill the Files panel; and smaller fixes. 18.4.0
(12 Dec): Send now on a message waiting for the agent; microVMs added by one command (`deploy/install.sh --microvms`,
or `deploy/microvms.sh` on an installation), with the VM host image published by each release; a microVM task's disk
about as fast as the host's, so PERF-012's microVM half, waived since 11 Oct 2026, is met; an upload to a microVM task
never waits for a free slot; a Stop frees its slot at once; GW-I-407's automated case; and oxidize-pdf 5.7.0. It was
verified end to end on its final build (§7). Before it: 18.3.1 to 18.3.4 (1 to 4 Dec), the [measurements
page](help/measurements.md) and the documentation site, live at https://agent.tensorquay.com since 4 Dec. The
[CHANGELOG](../CHANGELOG.md) says what each release changed.

**Dropped (the product owner, 4 Dec 2026):** moving a workspace between Docker and microVMs. A workspace keeps the
backend it was made with; the choice on Settings › Environments applies to new workspaces
([design note](design/workspace-move.md), kept for the record).

**First in the next feature release** (decided on 26 Dec 2026): a task's environment loads its history from the last summary
on, instead of the whole of it, so that its memory no longer grows with the task's age.

Then in this order (agreed with the product owner, 1 Dec 2026):
1. **Company-wide rules, the small version** (decided 1 Dec 2026): instructions every agent of the company gets, and
   ready-made role packs (an agent profile with its skills and connectors). No approvals and no workflow engine; the
   network stays the one hard guardrail. Its [design note](design/company-rules.md) is written.
2. **Long-term memory, its second part:** earlier tasks searched as history, a person's own tasks only (ADR-0041,
   section 5 and A8).
3. **Hooks** (PRD §6.1): scripts or HTTP calls before and after a tool call and at a session's start and end.
4. **Agent benchmarks** on the local model (the product owner's request of 21 Nov 2026); hosted models only within a
   budget the product owner sets.
5. **What applications built on the agent need,** as general gateway capabilities, with a design note first.
6. **Fix releases** as findings come in (§7).
7. **Later, when people ask for them:**
    - Previews on an origin of their own, an optional installation setting (a wildcard domain or a port range), so any
      build and any router works unchanged.
    - A dev server's live preview relayed out of the sandbox over its link. The sandbox never listens for
      connections. This needs a design record and a security review first.

**Decided against (the product owner, 1 Dec 2026):** single sign-on with Google or Microsoft (installations are local,
reached by an address on the office network and often offline, while that sign-in needs a public HTTPS name, the
server's internet access and an app registered by the company's IT); several organisations in one installation; warm
microVM snapshots, for now; custom images per team (environments do this); a GPU inside the sandbox.

**Swarms are dropped** (the product owner, 17 Nov 2026: "make it simpler and efficient first"). A goal is an agent
team's work, with rounds (18.1).

## 5. Parallel tracks
Engineering runs in three streams that own disjoint parts of the tree, so they progress in parallel and meet at each
gate: **agent and environment** (core loop, context, tools, runtime, sandbox backends and images; later channel tools,
local-model quality, Firecracker, agent teams), **gateway** (lifecycle, admission, relay, approvals API, egress
proxy, team, workspaces and channel APIs) and **web UI** (transcript, composer, approvals, workspaces, admin and channel
pages). The technical lead owns the documents, integration and acceptance.

### Track schedule by phase (set 23 Sep 2026)
Each engineer always has the next task queued; a phase closes with its gate report.

| Phase | Agent and environment | Gateway | Web UI |
|---|---|---|---|
| 2 Robustness + environments | Restart and kill-and-resume (031); parking resume (049); reconnect soak (SOAK-002 short, 062) | Environments API and template registry (033); admission, eviction, fair queue (048); parking (049) | Environment picker and switching (034); queued, sleeping and waking states (050) |
| 3 Safety | Permission broker, prepared actions, admin rules; session grants (040, 041); security suite in Docker mode | Approvals API and bindings; egress allow-list proxy; workspace from a git URL | Approval prompt; blocked-egress visibility |
| 4 Team | Git push tool; clone in the first sandbox | Users, invitations, workspaces (fork, share), personal API tokens | Workspace pages, sharing, admin pages |
| 5 Local-model quality | Compaction, fallback routes, the measured task set | Metering and rate limits per user | Usage and budget views |
| 6 Extensions | MCP client, connectors in the runtime, custom templates | Connector and profile registry API | Profiles, connectors and template pages |
| 7 Channels | Channel tools | Channel APIs | Channel pages |
| 8 Firecracker | Firecracker backend (Linux KVM host) | Backend selection, admission for microVMs | Status for the new backend |
| 9 Release hardening | Decision engine seam, soak, performance | Upgrades, backups, audit | Accessibility and performance budgets |
| 10 Agent teams, 11 Computer use | Team tools by role; X11/AT-SPI tools | Roles, delivery, wakes, budget; screen WebSocket relay | Helpers in the task list, the team panel; live screen view |

| Track | Runs during | Content |
|---|---|---|
| Documentation | all phases | Admin guide, protocol reference, API reference kept current in the same PRs |
| Benchmarks | Phases 1, 5 | Task set curation; result JSON schema; reproduction scripts; publication format |
| Security review | Phases 2, 4, 5 | Threat model updates (ARCHITECTURE §12); red-team test additions; dependency audits |
| Model coverage | Phases 1, 5 | Registry entries and E2E results per local model family; fallback tuning |

## 6. Estimates summary
| Phase | Weeks (one engineer + agents) | Cumulative | Visible result |
|---|---|---|---|
| 0 Foundation | 1 | 1 | CI, protocol, fakes |
| 1 Walking skeleton | 2–3 | 3–4 | **An agent run in the browser** |
| 2 Robustness | 2 | 5–6 | Survives kills and restarts |
| 3 Safety | 2 | 7–8 | Approvals, egress control, hardening |
| 4 Team | 2–3 | 9–11 | Users, workspaces, sharing, push |
| 5 Local-model quality | 2–3 | 11–14 | Compaction, fallback, measured task set |
| 6 Extensions | 2–3 | 13–17 | MCP, connectors, profiles, templates |
| 7 Channels | 1–2 | 14–19 | Agents and humans in one forum |
| 8 Firecracker | 3–5 | 17–24 | MicroVM mode |
| 9 Release hardening | 2–4 | 19–28 | v1.0 |
| 10 (v1.1) Agent teams | 3–4 | after v1.0 | A lead and its helpers |

The total is about the same as the layer-by-layer plan, but the first working product appears in week 3–4 instead
of week 12, and every later phase is judged on a running system. With a second person on the web UI from Phase 2,
the total is about 16–24 weeks. Deferring Firecracker to v1.1 (PRD §12 decision 3) saves 3–5 weeks.

## 7. Release process
**As practised since 1 Oct 2026 (PRD §12 item 16).** A candidate is a set of images built from one commit. It goes to
`main` only after all of these, on that same build:
1. The technical lead's full integration: every Rust suite in its own setup (unit, database, Docker, rootless network,
   microVM), coverage (G-04), every repository gate (`tools/check.sh`) and every web check step, the fake-front
   browser suite, **every** real-stack browser suite and gate demo, and the performance set (PERF-001 in release mode,
   PERF-010/011, the user-facing start, PERF-020). The verdict counts failed tests, failed gates and failed steps;
   a failure is explained and fixed, never rerun until it passes (ENGINEERING-GUARDRAILS §2.6).
2. The first-hour check: a fresh install and a new user's first session (the first-hour kit).
3. A 24-hour soak (SOAK, M5) with no other heavy work on the host.
4. The technical lead's adversarial review of every merged change and own pass in a real browser on the real stack
   (a new user, the main tasks, error paths, phone width, dark mode), with screenshots for the PO.
5. A TEST-PLAN audit: every P0 and P1 ID implemented and passing on the candidate, or its gap stated.
6. The PO's OK. Then a squashed commit to `main`, with the release notes.

**Amended 6 Nov 2026 (PO): the technical lead releases, through a pull request.** The team works solo under the
technical lead, who decides and ships each release without a separate OK from the PO. A release reaches `main` only
through a pull request opened by the TensorQuay account (never a direct push, never a personal account); the pull
request carries the release notes and the evidence of steps 1 to 5, so the PO can follow it and object there.
- **A feature release** (a new capability, a migration, a protocol change) keeps every step above, 1 to 5.
- **A fix release** (fixes only: no new capability, no migration, no protocol change) may ship the same day. It needs
  step 1 for the crates and images it changes and every repository gate, the first-hour check when a page or the
  Desktop changes, step 4, and the audit of the TEST-PLAN IDs it touches. It takes no 24-hour soak (step 3; decided
  on 25 Dec 2026): instead, every case related to what it changes is run on its final images, with an hour of idle
  connections (PERF-021) and five minutes under load with faults on purpose. Its release page says so.
  **Exception:** a fix release may change a capability or the protocol when its first lines in the changelog say so; it
  then takes every step of a feature release. 18.6.1 is the first: voice messages were a gap in what the agent already
  did with files (decided on 25 Dec 2026). It went out without step 3, the 24-hour soak, by a decision of the same day:
  18.6.0's had passed that morning, and what 18.6.1 changes in the runtime link and the sandbox lifecycle is tested case
  by case on its images. Its release page says so.

**Amended 9 Nov 2026 (the repository is public): releases are tags; `main` is where development happens.**
Reviewed pull requests reach `main` as they are ready, each with the required checks green; the steps above now
decide a release, which is an annotated tag `vMAJOR.MINOR.PATCH` on one commit of `main` and a page on GitHub's
Releases with its notes, not a squashed commit to `main`. MAJOR is a feature release, MINOR an improvement release
(no new capability, migration or protocol change), PATCH a fix release; every pull request adds its line to the
changelog's "Unreleased" section, and the release's pull request turns it into the version. A fix for an older
release goes to a `release/MAJOR.MINOR` branch from its tag. The past releases were tagged once, v17.0.0 to
v17.3.0 (CONTRIBUTING.md, "Branches, releases and tags").

**Amended 15 Nov 2026 (PO): from 18.0 a release has prebuilt images on the GitHub Container Registry.** The tag
runs `.github/workflows/images.yml`: the gateway, web and three runtime images, each built natively for amd64 and
arm64 the way `tools/release/release.py` builds them, checked (the architecture, the protocol revision, REL-I-003 to
REL-I-005, and pulled back through `deploy/pull-images.sh`, REL-I-006), then published as
`ghcr.io/tensorquay/tensorquay-agent-<name>:<version>`, one index per image. The local pipeline still publishes
nothing (REL-U-007). Before the release page lists the digests, the technical lead pulls the published amd64 images
by digest without signing in, runs the release image tests on them (`tools/release/test_images.py`: the SBOMs'
C1 to C6, REL-I-001, and REL-I-003 to REL-I-005), and runs the first-hour check on them; a failure holds the release
page and is fixed in a fix release.
A user installs either way (deploy/README.md, step 0); the test model is never published.

**Amended 24 Nov 2026 (PO): the scripted test model is published too, from 18.2.1.** A first try without a model
server then builds nothing on the user's computer: `tensorquay-agent-fake-model` is built, checked and published with
the release's other images, and `deploy/pull-images.sh --fake-model` pulls it (REL-U-014). It went into a fix release
as the one exception to "fixes only", by the PO's decision, for the quick start.

**Amended 17 Nov 2026 (PO): from 18.0, version numbers follow standard semantic versioning.** MAJOR goes up only
for a release that an existing installation can't take in place, and its upgrade notes say what to do. That means
any of these:
- a `gateway.toml` key removed or renamed
- a compose file, port or environment variable changed
- an API or wire-protocol change that older clients or runtimes can't follow
- runtime images that must be rebuilt or pulled.

MINOR goes up for new capabilities and improvements that upgrade in place: migrations the gateway applies at its
start, new API fields, new pages. PATCH is for fixes only. This replaces the 9 Nov mapping, where MAJOR counted every
new capability, migration or protocol change.

The release kinds above still decide the verification, whatever the number. A release with a new capability, a
migration or a protocol change keeps every step, 1 to 5.

18.0.0 stays a major release: its runtime images carry protocol revision 15 and must be rebuilt or pulled. The admin
Sandboxes page planned next is 18.1.0.

**Unchanged from v0.2:**
- Semantic versions; `main` always releasable behind gates; release branches only for fixes.
- A release produces: gateway, web and runtime images by digest; the Firecracker rootfs and kernel manifest; an
  SBOM; release notes listing pinned versions and the evaluation reports.
- Protocol changes are additive within a major version; a breaking change bumps the protocol version and keeps the
  previous version served for one release.

## 8. Reporting to the Product Owner
- A short written status at the end of every week: what passed, what is blocked, decisions needed.
- An evaluation report in `docs/evals/` at every gate, written by the technical lead: scope, what was independently
  verified, measurements with environment, limits of the acceptance.
- Decisions needed from the PO are collected in PRD §12 and updated as they are made.
