# ADR-0048: Go on from an earlier point of a task

## Status

Accepted on 29 Dec 2026 for 18.7.0 (proposed on 24 Dec 2026). The three questions the proposal left open were decided as
proposed; they stand under [Three questions](#three-questions-decided-as-proposed), each with what the other answer would
mean. All steps are written, tests first; which of them have run is for the release's own record to say, not for this page.

## Date

2026-12-24

## Context

A provider's filter can refuse a request. Today that ends the run, and it ends the task as well, though nobody says so:

- the refused message stays in the history, and so does everything before it, so the next request holds the same words
  and is refused again. All a person can do is start a new task, without the talk so far;
- the words the filter minded are often not the person's. A file, a web page or a command's output that the agent has
  just read is sent with the next request, and that one is refused;
- where a watcher wakes the task (ADR-0042), nobody even has to type: each new line it prints starts a run that is
  refused, up to `watcher_wakes_per_hour` times an hour.

The same is missing without any refusal. A talk takes a wrong turn, and ten messages later a person would like to go on
from the second answer. They can say "forget that", but the model still reads all of it.

What is there already bounds the answer:

- The history is append-only and the gateway's copy decides (ADR-0020). Event numbers have no gaps.
- One function in `tqa-context` turns the journal into the model's messages. It is used for the request, its pictures
  and PDF pages, and the plan for a summary.
- A compaction summary replaces everything up to a point, and the turns it replaced are also written to a file that the
  agent can search. Either can tell the model what a person wanted left out.
- During a run only the runtime writes events; with no sandbox the gateway may.

## Decision

A person chooses a point of their task to go on from. What came after it is **left out**: it stays in the history and
can be read on the page, but the model gets nothing of it. They can bring it back.

### What a person does

1. **Continue from here** stands under every finished answer that has something after it. A turn that failed or was
   stopped has **Go back to before this message** instead, as it has no answer to stand on. After several refusals in a
   row the newest one's button goes back to before the first of them; otherwise a refused message would stay in. Refused
   once more right behind a part that was left out for it, the button is **Go back further** and goes back before the
   last answer that is still in (decided on 25 Dec 2026). Going back to before the task's very first message is allowed:
   the task then starts afresh, with its files.
2. A question says what will happen before it does: how many messages are left out, and which answers; how many files
   have changed since then; what the agent forgets that it did, and what stays (section 16). Then the part folds to one
   line, with **Bring back**. Opened, it can be read, marked as unseen by the agent, and nothing inside it acts.
3. After a refusal the page names what the agent had just read, as the likely cause: before every refusal of the part,
   as the agent's own line does (section 11), and of a command only that there was one. It promises no more than is so:
   the provider doesn't say which words it minded. If going back was not enough, it advises to go further back.

### The gateway keeps the choice

4. **At once, and as the whole list.** `PUT /api/v1/conversations/{id}/history/left-out` chooses a point: it names the
   first message that is left out, the last event the page has seen, and what the page shows as left out. The gateway
   works out the part, keeps the list of parts with the task (one migration) and tells every open tab with a frame of
   its own, `history.left_out.changed`, which carries the list and is never stored. `POST` on
   `…/history/left-out/bring-back` brings back the part that begins at `from`, or everything when it names none, and
   names the same two things the page has seen. A task can have several folds, each with its own **Bring back**. Both
   answer what is left out now. The same request again changes nothing and gives the same answer.
5. **Refused, each time with a reason of its own and with nothing changed,** while a run goes on; while a message waits,
   for a slot, a sandbox or the end of a Take over; when something newer than the page's last event is there; when the
   page shows something else as left out than the gateway keeps; and when the request doesn't name what the page has
   seen; and while the newest message has no answer yet (`message_unanswered`), as after a sandbox was lost right behind
   it: the next runtime starts that message's run by itself, by the choice its journal holds, so a new one would come
   too late for it. These hold for bringing back as well. A choice writes no event, so without the list a second tab
   that has seen every event, but not the first one's choice, would choose without knowing. A point is also refused on
   an agent team's helper, in a lead's task before its helpers were started while their team hasn't ended, for an
   unknown turn, and as a 65th part. The rule is "nothing runs and nothing waits", not "no run": while a person holds
   the Desktop, a message waits without one. The reason also says what the person can do: take back a message of their
   own, of a watcher or of another task (section 15), or wait until a turn of the gateway's has gone out, as an agent
   team's or a channel's can't be taken back. It is asked under the task's row lock, in the transaction that keeps the
   choice. One gap of milliseconds stays: a message that has just been handed to the runtime and isn't in the history
   yet may go unseen; the choice then holds from the turn after it, and nothing is lost.
6. **Who may:** the task's owner, on the page or with their token. Tasks aren't shared, so anyone else is refused, an
   administrator included, as on the task's other routes.
7. **At most 64 parts.** Two parts become one first when no message lies between them. The choice's own event, or a line
   that a watcher printed, may: it is no turn. Only if 65 are left after that is the request
   refused.

### How it reaches the model

8. **Protocol revision 19** adds `history.left_out {parts}`, an event; `left_out`, the same list, on `user.message`;
   `failure` on `run.failed` (section 14); the error code `left_out_unreadable` (section 12); and
   `history.left_out.changed`, the list again, from the gateway to pages only, outside the history (section 4). A part
   is `from`, the sequence of its first message, `through`, the sequence of its last event; parts stand in the journal's
   order and don't overlap. No list means "unchanged"; an empty list means that everything is back.
9. **The next turn carries the choice, whoever starts it:** the person, a watcher, another task. Once a task has had a
   choice, the gateway sends the list with every turn. The runtime compares it with the last one in its journal and
   writes only a changed one, once, just before the message that carried it. So the journal keeps one writer. A message
   refused as busy writes nothing.
10. **What the model gets** is what it would have got if the part had never been, but for the environment and one line:
    - no message, step, tool result, thinking, picture or PDF page of it, and no path that a request adds pictures or
      pages by;
    - no summary that was made from it. A summary counts only if it was made from exactly what is in now: the newest
      that fits is used, and if none does, the loop makes one before the next step, as it does today;
    - nothing of it in the file of replaced turns, which is written again from what is in;
    - run notes as they were pinned before the part;
    - the environment as it is **now**, even if it was changed inside the part: the agent has to know where it runs.
11. **One line says so,** where the person went back to, as a system message: "The person went back to this point. Files
    may have changed since: before you change one, look at it as it is now." After a refusal of the content (section 14)
    it also names what came in after the last request the provider accepted: files by their path, web pages by their
    address without query and fragment, each quoted on one line and cut at 200 characters. Of a command it says only
    "what a command printed", never its text, as the model often writes that with the very words that were refused. So:
    Don't read again unless the person asks for it: "letters/3.txt", "https://example.org/page" and what a command
    printed. After any other failure it names nothing. It never says what else was left out. With nothing left out there
    is no line.
12. **Only the last list is read.** If the journal doesn't bear it out (it reaches past its own event, doesn't begin at
    a message, or ends inside a run), the run fails with `left_out_unreadable` (`action_needed`, section 14). Nothing is
    sent: passing over such a list would send exactly what the person left out. The page says it in the person's
    language and offers Bring back, which sends an empty list, and the task is whole again. To a gateway below revision
    19, which couldn't read the code, the runtime says `internal`. Which run is open doesn't hang on the list, so the
    runtime comes up on such a journal and can say so.
13. **An older runtime never gets the message with everything in it.** Its sandbox is replaced, as for a watcher's turn;
    if the new one is older than 19 too, a person's message is refused with the reason. Before a new sandbox is made its
    environment's image is asked for its revision, so none is made that could only end while it starts; the revision
    that the task's last runtime announced isn't asked, as it says nothing of an environment rebuilt since. What decides
    is the journal, not what is left out now: once `history.left_out` stands in it, a runtime below 19 gets no message
    of this task any more, also after everything was brought back, as it doesn't know the event. A choice taken back
    before any turn carried it never reached the journal, so an older runtime goes on.

### A failed run says what kind of failure it was

14. `run.failed` gains `failure`, one of three words. The runtime knows which; the gateway sees `provider_error` for all
    of a provider's. A history from before revision 19 doesn't say.

    | `failure` | When | What the page offers |
    |---|---|---|
    | `refused` | The provider refused the **content**: HTTP 400, 413, 422 or another 4xx not named below, or a refusal inside the stream whose code isn't about the account | Going back, first |
    | `action_needed` | Somebody has to act first: HTTP 401, 402, 403 or 404, or a refusal inside the stream about the key, permission, quota, billing or an unknown model; a lasting refusal by our own gateway; `left_out_unreadable`; a full workspace or state; a denied address; approvals taken away; the decision engine's stop | What to do first |
    | `passing` | What the runtime itself tries again: the provider away, busy or timed out; an answer that was cut or can't be read; and the rest: a run's budget, no progress, repeated failures, an internal error | What it offers today |

    - For section 11 only `refused` counts, so after an outage, a full workspace, or in a history that doesn't say,
      nothing is named.
    - **A watcher's lines wait** after `refused`, and after no other failure (this amends ADR-0042; decided on 29 Dec 2026).
      They stay, are listed as waiting, and go to the agent together once a run of the task has ended well, or once the
      person says so: by going on from an earlier point, or with **Send them now**. At most one turn's worth of them goes,
      the newest, and the turn says how many older ones it leaves out. After `action_needed` or `passing`, and after a
      failure that doesn't say, the next line is the next turn, and nothing is tried again by itself: whoever repaired the
      model's server or its key need do nothing in the task. In a full workspace they wait for room as well (GW-I-727).
    - Such lines don't count as "something waits" in section 5: going back is how the person acts on them. The choice is
      kept first, then they go.
    - A line that waited behind the failed run waits with the others and is no longer dropped. A person's own message
      never waits behind them. A Stop is no failure and no good end: a watcher goes on waking the task after it, and
      lines that wait since a refusal still do. Stopping a watcher throws its waiting lines away.
    - Whether they wait is read from the history each time, by the last run that ended well or failed and isn't left
      out; nothing else is kept, so a restart changes nothing. The lines have a state of their own, `waiting`, beside
      `queued`: they start no sandbox and hold no place.
    - In the list of waiting messages they stand beside the messages (`waiting_lines.items`), never among them. A page of
      18.6 that is still open after the upgrade refuses a whole list at a state it doesn't know, and with it the person's
      own messages. For the same reason a message whose environment is too old has the reason `sandbox_failed`, which that
      page knows, and says the rest in a field of its own, `cause: too_old` (decided on 25 Dec 2026; GW-I-582).
    - **A limit:** only lines that wait go by themselves. The line whose own run failed in an outage isn't sent again:
      it stands in the history, so the agent answers it with whatever wakes the task next, and sending it twice could do
      a thing twice. If it was the only one, nothing wakes the task. The page shows that turn as failed, with the
      reason, and says that the report has no answer yet and that the agent reads it with the next message it gets
      (WEB-U-812). After a refusal it says instead what leaving it out would change, since the next message would be
      refused as well.
    - Some providers answer an empty account with HTTP 400 or 429. That is read by the error's own code, never by its
      words (`provider_code`, protocol revision 19; LLM-U-065): somebody has to act. A provider that names no code there
      still reads as `refused`, or as one that may pass, with its words beside it.
    - That code goes on only as lower-case letters and underscores, at most 48, or as a number of at most six digits, and
      never when it looks like a credential: a provider may repeat the key it was sent in any field (decided on 25 Dec
      2026).

### Taking a message back

15. **A person can take a message back until it is handed to the agent.** Today that is refused as soon as the task has
    a sandbox, also while its runtime isn't linked, and the page says "It had already started." though nobody has the
    message. Section 5 sends people to exactly this: "a message is waiting; take it back first". An agent team's and a
    channel's turn stay the gateway's, as today. The price is a promise given up on purpose: a cancel may now succeed
    although a sandbox still starts for it, which finds nothing to do and goes when idle.

### What stays as it is

16. The question names each of these where it applies:
    - **Files.** Nothing is undone. The count of files changed since then compares the gateway's own records. In a
      shared workspace it includes other people's changes, so it says "changed since then", never "the agent changed";
      without a record it gives no number.
    - **A Desktop** and what is open on it.
    - **Always:** files, and anything the agent did outside the task. A command can have sent something, and no list
      knows it.
    - **Connectors.** Those the agent used in the part are named: what it did there stays, and it forgets that it did
      it. The history doesn't show whether a call only read, so the page says "used". A call whose answer didn't come in
      time is named too.
    - **Watchers.** They run on, and the task's header goes on counting them. Those started in the part are named by
      their command, as the agent forgets that it started them.
    - **Helpers** of a team that has ended: the agent forgets them, and what they did stays.
    - **What the agent posted** in channels or sent to other tasks.
    - **Notes in long-term memory** (ADR-0041) that were saved in the part. Every later run reads them, so after a
      refusal one of them may be the cause; the question names them, and removing one stays the person's choice.
    - **The file of run notes** keeps what was written in the part; only the pinned notes go back (section 10).
    - **Usage and the task's changes** still count the part. The context meter counts only what is in.

## Three questions, decided as proposed

| Question | Decided on 29 Dec 2026 | What the other answer would mean |
|---|---|---|
| When a person goes back to before their own message, does its text return to the box? | Yes, before anything they have typed there, and the files sent with it beside it. Never for a watcher's or another task's message | The box stays as it is; the text can be copied from the fold |
| Bring back after new messages were sent: does the part return to its place, or replace them? | It returns to its place, the new messages stay, and all stand in time order | The new messages are left out in its stead. That needs a question of its own and a way to return to them |
| May a person go back to before a lead's helpers were started? | Not in the first version while their team hasn't ended. The button is there and says why | Going back stops the helpers, and the question says how many and what is lost |

## What we decided against

- **Taking the part out of the history.** ADR-0020 stands: nothing is deleted, a mistake is undone with one press, and a
  person can always read what was said.
- **Keeping the choice in the browser** until the next message. A watcher would wake the agent with the old history, and
  a second tab would show another task than the first.
- **Letting the gateway write the event at once.** There would be two writers, and a race with a sandbox that is
  starting.
- **Naming the command** that brought the refused words. Its text often holds them, so the line could cause the next
  refusal, and it would tell what was left out.
- **Locking the file** that was read before a refusal. Any command could read it past the lock. The line to the agent is
  an instruction, so the page says that the agent "is told not to", never that it won't.
- **`internal` for a choice that can't be read.** The page couldn't tell it from any other internal error, so it
  couldn't offer Bring back.
- **`DELETE` for Bring back.** It needs a body, and some proxies in front of a customer's server drop or refuse one.
  Bring back would then fail there, and only there.
- **A point inside a turn.** A run refused at its seventh step loses the six before it from the agent's memory; their
  files stay.
- **A yes or no, "trying again may help",** instead of the three words. A refused talk and a refused account would both
  be a no, and going back helps only the first.
- **One rule for every failed run.** With the same waiting times for all, a refused task would cost a refused request
  every hour for good; if every failure waited for a person, an outage of ten minutes would silence a whole night's
  watch.
- **Allowing a cancel only once the sandbox has started.** The page would go on saying what isn't true while one starts.

## Consequences

- A refused task can be used again, with its files and everything that was said before the refusal.
- **Going back can't promise that the next request passes.** If the words stand further back, the person has to go
  further back.
- **The model may read a file that was left out all the same.** It is told not to; how often it does so is to be counted
  with real models before the release, not assumed.
- One more model call where a summary no longer fits. Up to the point the request is the same as before, so a provider's
  cache can still serve that part.
- **The way back needs the backup.** 18.7.0 has a migration, so an earlier version can't use its database. After going
  back, a part left out since the upgrade is in again. The upgrade list has to say both.
- A page from before the upgrade shows the task as it was until it is loaded again; a message sent from it follows the
  choice.
- A client of the API that doesn't know the event still gets every event, those of the part included. Only the model's
  view changes.
- A task's digest (ADR-0041) may quote a left-out answer until the next run has ended.
- Built in steps, each green by itself. Until the page offers it, nobody can leave anything out from there; the route
  goes in together with the page, not before.

## Links

- Tests: PROTO-U-053 (the protocol); CTX-U-024 to CTX-U-030, CORE-U-105, CORE-E-045 (what the model gets, the file of
  replaced turns); LLM-U-064, RT-I-100 to RT-I-103 (the runtime); GW-I-578 to GW-I-585, GW-I-594, GW-I-597, GW-U-313
  (the gateway's choice); GW-I-596, GW-I-581, GW-U-325 (a watcher's lines); GW-I-595 (taking a message back); WEB-U-736
  to WEB-U-741, WEB-U-755, WEB-U-756, WEB-U-808, WEB-E2E-230 to WEB-E2E-233 (the page).
- ADR-0011 (the runtime link), ADR-0020 (the history), ADR-0026 (protocol revisions; its table gains 19), ADR-0034
  (agent teams), ADR-0039 (the Desktop and its Take over), ADR-0041 (long-term memory), ADR-0042 (watchers; amended by
  section 14).
- TEST-PLAN GW-I-173, whose promise section 15 gives up on purpose.
