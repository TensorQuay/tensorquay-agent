# ADR-0016: Activeness from lifecycle events, and sandbox admission

## Status

Accepted

## Date

2026-09-22

## Context

A sandbox holds memory and processes on someone's own machine, so it cannot stay alive after the work is done. The
question is how the gateway decides that a sandbox is still needed. Inferring it from traffic is the common shortcut
and it fails in both directions: a long tool call with no output looks dead, and a connected but idle process looks
busy. A reviewed implementation did exactly that, refreshing the idle timer on the connection's own keep-alive
replies, which meant no sandbox was ever retired.

## Decision

- A run is active from `run.started` until its terminal event. Those events come from the runtime's supervisor, which
  owns the loop task and therefore knows whether it is alive.
- The idle window is measured from the last accepted action or run lifecycle event. Socket traffic, pings, pongs and
  supervisor heartbeats never extend it, and a sandbox whose run is active is never idle.
- Heartbeats mean liveness only: a run that is busy but silent for three intervals is declared dead and its sandbox
  destroyed, with the run left resumable.
- Processes are not an input. A background process does not keep a sandbox alive, and the user's explicit keep-alive
  pin is the only way to hold one open.
- Admission divides a configured share of the host by the per-sandbox limits into slots, with a per-user cap. When no
  slot is free the gateway evicts the longest-idle warm sandbox, otherwise it queues the run with per-user fairness.
  A busy sandbox is never evicted before its maximum lifetime, and a pinned one is never evicted.
- A run waiting on a person or a channel is parked: the sandbox is destroyed and recreated when the answer arrives,
  so a slow approval never holds hardware.

## Consequences

- Retirement is decided from the same journal that drives resume, so it is testable without a live sandbox.
- A gateway restart reconciles its table against the backend's inventory rather than trusting memory.
- Idle rules must be tested with a window larger than the keep-alive interval, or the test proves nothing.

## Amendment: background processes stop when the command returns (1 Oct 2026)

A shell call owns every process it starts. When the command returns, the shell stops its process group and the
runtime, the sandbox's child subreaper, kills every other process that escaped it (a `setsid` child, a double fork)
before the call answers; the answer says that background processes were stopped. Only the MCP servers the runtime
itself started are left running. So a server or a watcher lives only within the command that started it: a model
that needs one starts it, uses it and gets its output in the same command. The keep-alive pin keeps the sandbox and its
workspace, not processes. This is what the shell and runtime already do; it is recorded so the tests and documents
stop promising more (TEST-PLAN TOOL-U-006, TOOL-U-008).

## Amendment: an administrator's stop (17 Nov 2026)

An administrator may retire another person's idle sandbox from the Sandboxes page (the design note of 17 Nov 2026).
The stop is eviction's decision without its pinned and keep-sign-in exclusions: a sandbox whose run is active, one
still starting, one with a message queued or sending, and a Desktop whose screen a person holds are refused, so an
administrator never ends a person's running work (the person can cancel it themselves). The retire is the same the
reaper delivers (`Teardown::Administrator` through the switch flag); the task keeps its workspace and journal, and its
next message starts a new sandbox. It is audited, counted and told to the owner as a notice. Activeness stays what the
lifecycle events say, never what the page shows: the listing's states are read from the same events and phases.

## Amendment: one view per admission pass (18 Dec 2026)

An admission pass reads the line (each owner's live sandboxes, which order it), the free places and the live Desktops
from one snapshot of the store, taken after the pass's own tidying writes (work refused or withdrawn leaves the line
first). Read one by one, a sandbox that ended between the reads was still counted in the line's order but no longer in
the places, so a later message from someone else could take the place ahead of a run that had waited longer
(GW-I-491). A sandbox that ends after the snapshot frees its place for the next pass, which its end already asks for;
nothing a pass decides is undone by a later read. The writes a pass makes (a grant, a hand-over, an eviction) still
check the store as they are made, as before; an eviction asks first whether a place freed since the view, and then
nobody goes (GW-I-492).

## Amendment: a Desktop its person takes over as it closes stays (22 Dec 2026)

A retirement is decided first and made a moment later: by the worker's own pass (idle, at its lifetime) or by a pass of
the admission that asks the worker (a hand-over, an eviction). A Take over could begin in between, and the Desktop was
closed under the person who had just taken it over. Nor did a Take over look at a closing under way: it gave its person a
Desktop that was already going. Both now meet in one step, under the screens' own lock, as the closing is written:

- **A closing the gateway makes on its own account** (idle, at the lifetime, idle or at work, a hand-over, an eviction, a
  runtime too old for a channel's wake) asks whether a person holds the screen. If so nothing closes: an eviction frees
  its place, so another sandbox may go, and what waits asks again once the screen is handed back. A lease that ran out
  changes nothing here, as a held Desktop isn't dead (GW-I-499); one nobody holds goes as before (GW-I-031).
- **Otherwise the Desktop is marked as stopping**, and so it is by every other teardown (an administrator's Stop, a
  changed environment, a deleted task or workspace, lost access, the quota, a failed start), which don't ask. A Take over
  asked from then on is refused: the socket closes with `4409 sandbox_stopping`; no hold, no notice.
- **A pin is read again in the same statement** (GW-I-556, GW-I-557): with a kept sign-in as an idle or an evicted sandbox
  closes, and alone as a workspace is handed over, there only while its lease runs.
- The mark goes with that sandbox, or when its closing comes to nothing (new work, a pin, a store failure). It is in
  memory, as the hold is.

## Links

- ARCHITECTURE §4.4; ADR-0020; TEST-PLAN GW-I-010, GW-I-491, GW-I-492, GW-I-503, WEB-U-713, RT-I-004, TOOL-U-008; the Sandboxes page design note
