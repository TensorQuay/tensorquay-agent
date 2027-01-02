# Helpers: ask a task to lead
<!-- Tests: WEB-E2E-024, E2E-AGENTS-020, E2E-AGENTS-021, E2E-AGENTS-022, E2E-AGENTS-023, E2E-AGENTS-024,
     E2E-AGENTS-025 (v1.1). -->
From v1.1. Your administrator turns helpers on for your installation.

Some work splits into parts that can be done side by side: a report from several sources, a review of several
documents, a few ideas to try. A task can lead helpers for that. It plans the work, starts a helper for each part,
gives each one a brief, reads what they report and puts the result together. You watch, and step in when you want.

Helpers cost more than one task: each one does its own work with the model. For work that doesn't split, one task is usually
as good and much cheaper.

## Start
There's no button for it: start an ordinary task and ask in words, for example "Write the Q3 report, with a helper
for each region's figures, then combine them" The task decides how many helpers it needs, up to the most your
administrator allows, and writes each one's brief. There is nothing else to set up.

A helper can start from one of your agent profiles, such as Legal reviewer, when you ask for it ("have the Legal
reviewer check the contract") or when the lead chooses it. It then works with that profile's instructions, model and
environment. It never gets more access than the lead task has: tools or connectors the lead task can't use are left
out.

In the sidebar, the lead task's row gets an arrow at its start and the number of helpers at its end. Choose the arrow
to see the helpers under it; they stay closed until you do. Each is named by its job, such as Researcher, with its
state's mark. A search finds helpers too, each saying whose helper it is. While the team works, when a helper is
stuck or has failed, the number's place says so, for example "1 stuck"; once the team has ended, the row shows the
number again.

## Follow the work
- The lead task's page has a strip under its title: each helper with its state, how much of the team's budget is
  used, and the time left; hold the pointer on the budget for the exact figures. Choose a helper to open it. With
  more than four helpers, the strip ends in "+2" (or however many more), which opens **All helpers**: every helper
  with its state and its last message, and its menu (the three dots) with **Open** and **Stop helper**. On a phone the
  strip is one line, such as "3 helpers · Budget 20% used", which opens the same list. Once the team has ended, the
  strip says how, for example "Finished · 20% of the budget used", in place of the budget and the time left.
- Team messages show in the lead task's conversation as quiet lines: what the lead asked, and what each helper
  answered or reported. Choose a line to read all of it.
- The team's steps read as what was done, like any task's steps: on the lead task, "Started a helper: researcher",
  "Gave writer more work", "Asked every helper", "Told every helper a decision", "Asked you a question", "Read what
  researcher has done", "Took the files a helper handed back", "Stopped writer", "Checked for reports" and, when it
  finishes, "Wrapped up the team's work"; on a helper, "Reported to the lead" (or "Answered the lead", "Asked the
  lead") and "Checked for messages from the lead".
- When new team messages wait for a lead task or a helper whose turn had ended, it starts again by itself, and its
  page shows a quiet line, "New team messages", at the start of that turn. It isn't something you wrote; who wrote is
  in the team's messages. While that turn waits for a free slot, or for its sandbox to start, the same line shows
  where a waiting message would, with no Cancel: the team needs it to read what waits.
- A helper's page is a normal task page. Under its title, a line such as "Helper of Report on Q3 · researcher" links
  back to the lead task; then its **Brief from the lead**, and its work, live. While its first turn waits (for a free
  slot, or for its turn on the lead's files), a quiet "Brief from the lead" line shows where a waiting message would,
  with no Cancel; the brief itself shows once it starts.

A helper's page and **All helpers** say **Own copy** or **On the lead's files** when known. An independent copy
lets helpers edit files in parallel, but each helper that needs a Desktop still needs a free Desktop session.

A helper's state is one of **Working…**, **Waiting for the lead**, **Waiting for a slot**, **Preparing its
environment…**, **Starting…**, **Stuck**, **Done**, **Stopped** or **Failed**. When a helper waits for something
else, it says that instead: a free Desktop, its turn on the lead's files, or one of your own tasks to finish. The lead
task is told when a helper stops without reporting, gets stuck or fails, and decides what to do next.

A helper shows **Failed** when its work stopped with an error, when its environment didn't start, or when that stopped
again and again (five times within ten minutes) and the installation stopped replacing it; the lead's row in the sidebar
then ends, for example, "1 failed". The helper keeps its task and its place: the lead's next message to it, or yours on
its page, starts it again, and it shows **Working…**. One whose environment didn't start reads its brief first then. A
helper that couldn't get its copy of the files also shows **Failed**, but it can't be started again, and its place is
free.

## Step in
- Write to the lead task as you would to any task.
- Write to a helper on its own page, as to any task. While the team works, the line under the message box,
  "The lead task sees what you send here.", is there because the lead is told what you wrote. Once the team has
  ended, the helper is an ordinary task, and the line goes.
- To disagree with a decision, tell the lead task, for example "No, use format Y". It reads your message and decides
  again.
- To answer the lead: when the team needs you, the lead task asks. Its status says **Waiting for you**, and its row in
  the sidebar gets an amber dot where it is. The question is in the conversation; answer it in the message box, and
  the question then says **Answered**. The lead may keep working while it waits.

Helpers never ask you directly: they ask their lead task, and the lead asks you if it needs to.

## Files
The lead gives each helper either its own copy of the files, so that helpers can work side by side, or the lead's own files, which they then take turns on. A helper with its own copy sends the files it made with its report,
and the lead task takes them into its workspace: they land in `uploads/`, with the helper's name in front, such as
`uploads/researcher-notes.md`. Nothing there is replaced: a name that is taken gets a number. The lead can then move
them where they belong; ask it to if you want them in a certain place. One report carries at most 32 files, each no larger
than a file you may attach yourself (25 MB, unless your administrator changed it): more files go in an archive, and a larger
one in parts.

The lead may go on working while its files are copied for a helper. A file that can't be copied at that moment is left out, and
the helper reads how many are missing and a few of their names, so it can ask the lead for them.

## Stop
- **Stop** in a lead task's message box stops only the lead's own step: its helpers keep working. The button says so
  while helpers work, and once the lead has stopped, the line under its title says "Helpers are still working." with
  **Stop team**. A report that was still waiting for the lead wakes it again; one it had just been woken for ended with
  your **Stop**, and the line under the title then says how many messages wait unread. Write to the lead, and it reads
  them.
- **Stop team** in the lead task's menu (the three dots), or beside "Helpers are still working.", stops every helper
  at once, after asking you; their tasks and files stay.
- **Stop helper** in a helper's menu (the three dots) stops that one, and the lead is told not to give its part to
  a new helper unless you ask. A helper that is **Done** or **Failed** can be stopped too: until then it keeps its
  place among the helpers the lead task may have, in case the lead gives it more work, and stopping it frees the place.
- A team also stops when the lead says it's done, when it has used its budget or its time, or after a while with
  nothing happening.

When a team stops, the lead task's conversation gets a summary: why it stopped, each one's share of the work
(the helpers and the lead task), their reports and the files they handed back. Every task stays: you can carry on with the lead task or with any helper, as with any task.

When a helper is stopped before it has reported, the lead task gets the files that helper changed in its own copy. Where
your administrator runs tasks in microVMs, it doesn't: a line in its conversation says so, and the files stay in the helper's own task.

## Rounds
<!-- Tests: GW-I-330 to GW-I-338, GW-U-221, GW-U-222, SEC-067, WEB-U-497, WEB-U-505 to WEB-U-508, E2E-AGENTS-040,
E2E-AGENTS-041. -->
A team works in rounds. When a team has stopped, a follow-up you send to its lead task can start the next round: the
lead may then bring back helpers that have finished and add new ones, and the round has a fresh budget and time of its
own, from the administrator's current limits. Only your follow-up starts a round, one per message: a helper's report or
the lead's own work never does.

- Bring a helper back: the lead names a finished helper to bring it back. It is the same task, with its history,
  its brief and its reports, and it carries on in its own copy of the files as it left it. The lead can instead give it
  a fresh copy of the lead's files, which discards the helper's changes it hadn't reported. A brought-back helper gets
  no more than its lead has now: if you narrowed the lead task's profile or its servers between rounds, so is the
  helper.
- Write to a helper between rounds: what you send a helper while its team has stopped is part of its task when the
  lead brings it back.
- What the page says: from round 2 on, the strip under the lead's title starts with the round ("Round 2"), and
  **All helpers** marks a helper the lead didn't bring back "Not in this round". The lead task's conversation shows a
  quiet line when a round starts, and each round ends with its own summary, named from round 2 on ("Round 2: …"): that
  round's reports and each helper's share of that round's work.
- When a task can't lead: a team whose lead task was deleted, or whose person's account was turned off, has ended
  for good and doesn't start again. A task that may not lead helpers (helpers are switched off, it was a helper itself,
  or its environment is too old) is told why in words and does the work itself; its conversation says "Can't lead
  helpers here" with the reason.

To take one helper's part further without a new round, write to that helper: it keeps its own work and files.

## Delete
Deleting a helper removes that helper, its messages and any files it sent that the lead hadn't taken yet. The lead is
told. Deleting the lead task removes the team: its messages, every helper's task and the helpers' own copies of the
files. Helpers still working are stopped first. The lead task's own workspace stays, with the files placed in it. The
confirmation names each helper that goes; if a helper started after you opened it, it says so, and you check the names
and delete again.

## How many helpers
A lead task has at most as many helpers at once as your administrator allows (3 unless they changed it). A helper that
is **Done** or **Failed** still counts until it is stopped. At the limit, the lead isn't given another helper: it is
told why, and carries on with the helpers it has, or stops one to make room.
