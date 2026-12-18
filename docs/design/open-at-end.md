# A task opens at its end

**State:** accepted by the technical lead, 15 Dec 2026, for 18.5.1 (a fix: no product change). **Builds on:** the
transcript store (`web/src/transcript/store.ts`), the follow hook (`use-follow.ts`, WEB-U-219, WEB-U-378, WEB-U-567),
the task record's `run_status` (GW-I-120).

## The problem

The Product Owner opened an existing task and saw its content run from the beginning to the end before it settled
(15 Dec 2026): "cannot we just jump to the end, not scroll?"

A task page has no history of its own. It opens the task's stream, and the gateway replays the task's events from the
first, a page of up to 1,000 at a time, then closes the replay with the task's current state (a second
`session.ready`, sent only when something was replayed), then sends live events. The store applies each frame and tells
the page once per animation frame, and the follow hook puts the view at the bottom of whatever is there. So each frame
showed the bottom of a longer part of the history: the view ran down the task. On the fake front's 100-turn task
(10,000 events) on a slowed connection, the page drew 160 frames before the last turn was there, showing 1, 2, 3 …
turns (WEB-E2E-167, red on 2dcc101df). A reader who touched the wheel meanwhile paused following, and the page then
stopped part-way with "Jump to latest · 99+".

## Options

|                                                        | What changes                                                                                                                                                                                                       | For                                                                                                       | Against                                                                                                                                |
| ------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | --------------------------------------------------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------- |
| **A. Hold the replay in the store**                    | On a first load, the store applies the replayed frames but goes on showing its loading state until the replay ends, then shows the whole history at once; the follow hook puts it at the end before it is painted. | Web only. One render instead of one per frame, and no "What should we do?" flash before the first events. | It needs to know where the replay ends.                                                                                                |
| B. Hide the transcript until the content stops growing | A timer on the content's height.                                                                                                                                                                                   | No protocol knowledge.                                                                                    | A guess: a slow page read mid-replay shows the half again. Every partial render still costs.                                           |
| C. Read the history over the events route first        | The paged read the catch-up uses, then the stream from its end.                                                                                                                                                    | The end is known.                                                                                         | A second load path for every task; the paged read doesn't apply the stream's per-viewer rules for key notices (ADR-0037, Amendment 1). |
| D. The gateway always closes a first replay            | A second `session.ready` even when nothing was replayed.                                                                                                                                                           | A sure end for every task.                                                                                | Every client sees one frame more; the gateway's stream tests read frames in order, and many would change.                              |

## Decision: A

Where the replay ends, without a gateway change:

- A task that has run has events, so its replay is never empty, and the gateway closes it with a second
  `session.ready`: that frame ends the hold.
- A task whose record says it never ran (`run_status` idle or missing) has nothing much to replay: no hold.
- Anything that isn't a plain replay ends the hold at once and the page shows what it has, as before: a dropped
  stream, a gap, a frame the page can't read, a catch-up read. An error frame alone doesn't: the gateway says that the
  latest message failed to start before it replays the history, and an error that ends the stream closes it.
- A bound: a replay still going after 10 s shows as it comes, as before, so a slow link never sees an empty page for
  long.

The store keeps applying every frame (the catch-up and quiet-stream checks read it); only what the page reads
(`getSnapshot`) and its notices are held. A later reconnect never holds: the page already shows the task. The catch-up
that starts when the record says a run ended waits on while a held replay still moves.

**A task started in this tab.** Its record was made before its first run, as idle, and the page kept it, so coming back
to the task within the page's cache read as a task that never ran. Leaving the page now puts the task's latest run in
that record, if the run is newer. It isn't written while the page is open: the page tells a new run from a replayed one
by the record it was opened with (WEB-U-414), and a sandbox whose clock is behind would stamp a new run before the last
one's end and lose its Stop.

**Why the latest message failed (WEB-U-611).** The gateway says it once, before the history, and the replayed runs clear
it, so a page opened later kept only the header's small line. The store says it again when the replay ends, if the task
still stands so.

## What goes on now, while the history loads

**The problem** (found on 16 Dec 2026 by using the page on a slow line). The page reads "what goes on now" from the
transcript's latest run. During a replay that is whichever old run is passing by. So on a task that works, the header
said Done and Working in turn, the box offered Send, and Stop went out for the old run. The runtime drops a cancel for a
run that isn't going, without a word: the person had pressed Stop and the agent worked on. 18.4.2 does the same.
Holding the history back (above) hid Stop as well, for up to 10 s.

**Options.** Waiting with Stop until the replay ends leaves a person without it for as long as the line is slow (30 s
for a 2 MB history at 100 KB/s), and a press is lost if they leave. A cancel without a run id would stop whatever goes
when it arrives, also a run the person never saw. The task's record can name the run that goes: chosen.

**Decision.**

- The stream's first frame says how the task stands (its environment, its place in the queue, why its latest message
  failed). The store shows the page that as `opening`, at once, until the history is in. The header, the box and Stop
  follow it; the transcript's turns, the context meter and the lists below go on following the history.
- A slow line can take long, and runs end and start meanwhile: a message goes out, Send now starts the next run, another
  window stops this one. The stream only tells after the history. So from 3 s on the page asks the task's record every
  3 s, and `opening` follows its `run_status` and `run_id`. A task that loads faster is never asked for.
- `GET /conversations/{id}` names the run that goes in `run_id`, only while one goes, and only on a task's own read: the
  list reads many tasks, and none of its rows has a Stop. Until the history is in, Stop and Send now read that record
  afresh and go out for its run; if none goes any more, nothing is sent. Stop then stays busy until the history is in or
  another run goes; after Send now it is free at once, since that always starts the next run.
- The history is in at the replay's closing session frame, at a read of the events up to their end, or when the record
  says that the task never ran. The 10 s bound isn't an end: it only shows what is there. Nor is a stream given up: the
  page stands still at an old run then, so what goes on still comes from the record, and Stop still goes out for it.
- A dropped line isn't an end either. The stream that opens next says again how the task stands. If the line dropped just
  before the history's end, that stream has nothing to replay, and the gateway closes it with nothing: live events follow
  its opening at once, or nothing does. So there the record also tells the end: the history is in when the transcript has
  come to the run that goes; if none goes, when nothing more has come since it was last asked (the run may have ended
  right behind the opening). A first load's history isn't empty: the gateway closes it.

## Tests

- WEB-U-580 (store): a first load shows its loading state until the closing `session.ready`, then the whole history
  in one notice; a record that says idle, a stream error, a gap, an unreadable frame and the bound each end the hold; an
  error frame doesn't; a reconnect never holds. Leaving the page puts the latest run in the task's record.
- WEB-U-611 (store): the failure's words are back when the replay ends, only if the task still stands so.
- WEB-E2E-167 (fake front): the 100-turn task opened on a slowed connection draws no frame with part of its turns, and
  its last frame is at the end: a task that ended well, one whose last message failed to start, and one started in this
  tab that its person comes back to.
- WEB-E2E-176 (fake front): a task whose last message failed to start still says why after a reload, at 1280 and 320 px,
  and no longer once the next message has run.
- WEB-U-617 (store and page): `opening` is what the stream's first frame says, whatever passes by, until each of the ends
  above, over a dropped line too; Stop goes out for the run that the record names, sends nothing if none goes, says why
  if the record can't be read, and asks nothing of it once the history is in.
- WEB-E2E-180 (fake front): the 100-turn task opened on a slow line while its 101st run goes: Stop shows within 8 s and
  stops that run, pressed at once, as the history scrolls in, and after the line was gone for a moment.
- GW-I-466 (gateway): a task's own read names the run that goes, and only while one goes.
