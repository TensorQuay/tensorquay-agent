# When each message was sent and answered

Status: proposed for 18.6.0, from the Product Owner's request of 18 Dec 2026 ("when is the last message's response
time"). This note says what to show and how, and the tests that prove it, before any code.

## The question

A task's page shows no time at all: a person looking at a long finished answer can't tell when they asked, or when the
agent answered. Only the task list shows the last activity ("5 min ago", `conversations/RelativeTime.tsx`).

## Proposed

A quiet time under each turn, in the reader's own time zone and language:

- **Under each message the person sent:** the time the agent got it ("10:42").
- **Under each answer, at its end:** the time the run ended, with how it ended: "Answered 10:47", "Stopped 10:45" or
  "Failed 10:45". It leads the answer's summary line ("Answered 10:47 · Worked for 5 min · updated 1 file"), and
  that line never breaks after a dot. A run still going shows no end time (its live line says it works).
- **The day, when it isn't today:** "17 Dec, 22:10"; another year: "17 Dec 2025, 22:10". The locale's own order and
  clock (12 or 24 hours) through `Intl.DateTimeFormat`.
- **The full moment on hover and on keyboard focus:** weekday, date, time and time zone ("Friday, 18 December 2026,
  10:42 GMT+8"), and it is what a screen reader reads.
- **On a phone** the message's time is the same one line under the bubble. The answer's end time has a line of its
  own, above the summary, with no dot ("Answered 17 Dec, 22:14", then "Worked for 4 min · …"). Neither wraps its own
  words.

A message that waited (behind a run, or for a place) and went with others as one turn shows the time it went, the time
the agent got it, once for the turn. The time it was typed is not shown (see Decided, below).

## Where the times come from (no gateway change)

Every journal frame carries `ts` (RFC 3339), live and on every replay. The page already keeps a run's `startedAt` and
`finishedAt` from those frames (`transcript/runs.ts` `recordRun`), and a person's message knows its run (`runId`). The
message's own frame time is the one thing the page drops today (`transcript/reducer.ts`, `message.user`).

Whose clock: `ts` is stamped by whoever writes the frame. The runtime stamps its frames with its own wall clock
(`tqa-runtime/src/wall_clock.rs`); in Docker that is the host's clock. A microVM's guest clock is the guest kernel's,
and the guest's deny-list refuses `clock_settime` and `settimeofday`, as Docker's default profile does
(`tqa-vm-init/src/seccomp.rs`, SBX-C-007), so an agent can't move it; whether it stays with the host's over a long run
is checked on the real stack (SBX-F-045). An end the gateway writes itself (a task that may no longer run) is stamped by
the gateway's clock. The gateway also keeps its own `created_at` for each event; the page doesn't get it, and needs no
new field while the two agree.

## Components (web)

- `transcript/types.ts` and `reducer.ts`: the `user` item keeps `at` (its frame's `ts`).
- A new `transcript/TurnTime.tsx`: a `<time dateTime=…>` with the short form shown and the full form as its tooltip and
  accessible name; it reuses `absoluteTime`'s `Intl` approach (`conversations/RelativeTime.tsx`), with the weekday and
  the time zone added.
- The answer's end: under the last part of the run's answer, from `runs[runId]` (`status`, `finishedAt`).
- Strings in all ten languages: "Answered {time}", "Stopped {time}", "Failed {time}".

Not in this change: the time a waiting message was typed; times in the team view, a channel's page or the Activity log;
how long a run took.

## Decided

A message that waited shows the time it went, the time the agent got it, once for the turn (decided on 18 Dec 2026).
The time it was typed can come later if asked; it would need the waiting list's `created_at` kept for sent messages, a
small gateway read.

## Tests

WEB-U-651 to WEB-U-654, WEB-E2E-200, WEB-E2E-201, SBX-F-045.
