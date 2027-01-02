# Tasks

<!-- Tests: WEB-E2E-004, WEB-U-013, WEB-U-015, WEB-U-016, WEB-U-017, WEB-U-018, WEB-U-031, WEB-U-071, WEB-U-072, WEB-E2E-018, WEB-U-119, WEB-U-558, WEB-U-736 to WEB-U-741, WEB-U-755. -->
A task is one piece of work with the agent: your messages, the agent's answers and everything it did in between. Your
tasks are listed in the sidebar, grouped by when they were last active, newest first.

## Find a task
The sidebar groups your tasks into **Today**, **Yesterday**, **Previous 7 days** and **Older**, eight at a time;
**Show more** shows eight more of a group. The list goes back 1,000 tasks; search finds older ones. Once you have eight tasks or more, **Search** under **New task** (or `Ctrl K`,
`⌘K` on a Mac) opens **Search tasks**: it finds every task whose title contains what you type, however old. Choosing
one opens it; Escape closes the search.

A mark beside a task shows how it is doing: a turning circle while the agent works, and a cross when it failed. A
finished or stopped task has no mark.

Each group's heading says when its tasks were last active. Point at a task to see its full title, its workspace and
the exact time.

## Start a task
Choose **New task** in the sidebar. The page asks "What should the agent do?". The bar at the top and the message box
show what the task will use, and you change it right there:

- **Model** and **Environment:** the two small choices at the right of the bar at the top, such as "DeepSeek Flash" and
  "Workstation". Choosing one applies at once. On a narrow screen they show as icons; the chosen name is in each one's
  tooltip and at the top of its list. Your administrator decides which models are offered; each environment
  lists its tools, such as **Shell**, **Python**, **Node.js**, **Build tools**, a **Browser** and **Data** (Python's
  pandas, matplotlib and openpyxl, for tables, charts and spreadsheets). An environment with the **Desktop** tool gives
  the task a screen the agent works on, which you can watch and take over (see [The desktop](desktop.md)).
- **Add** (the + at the bottom left) adds more: **Attach files**, **Workspace…** (the files the task works on; by default a task gets
  a new, empty workspace, and you can pick an existing one to continue work on its files, see
  [Workspaces](workspaces.md)) and, when you have agent profiles, **Agent profile…** (a ready-made setup for the task:
  its instructions, model, environment, tools and limits; manage them under **Agent profiles** in **Settings**). What
  you pick shows above your message; its × takes it off again. A choice the agent profile makes reads **Set by the
  agent profile …** and can't be changed for this task.

Type your message and press Enter to send (Shift+Enter starts a new line). One message holds about 65,000 plain letters
or about 21,800 Chinese characters; for more, attach the text as a file. Or choose one of the suggestions under the
message box, such as **Make a sample sales spreadsheet and chart the totals by region**, to start from it; with a
workspace that holds files, they suggest work on its files, such as **Explain the files in this workspace**. The task takes its title from
your first message; after the first answer it gets a short name of a few words, such as "Sales CSV cleanup". Click the
title in the task header (or choose **Rename task** in its … menu, or in the task's menu in the sidebar) and type a new one: Enter or
clicking elsewhere saves it, Escape keeps the old one. A name you choose stays.

Text you haven't sent stays in its message box while this browser tab is open, for up to 12 hours: you can open another
task and come back, or reload the page. So does a paste too long for one message, up to a million characters. If you're
signed out while you write, sign in again in the same tab and it's there. Attached files aren't kept, and **Sign out**
removes the text. To start over on New task with an empty box, choose **New task** again.

If the page says "No model routes are available. Ask your administrator to configure one." or "No environments are
available. Ask your administrator to configure one.", ask your administrator. An administrator is shown where to fix it
instead: "No model routes are set up yet: add one in Settings › Administration › Models.", with **Add a model route**,
or "No environments are available yet: see Settings › Administration › Environments.", with **Open Environments**. Under
the message box, "Tasks can't reach the internet: no sites are allowed yet. Ask an administrator to allow sites." means
the installation allows no website yet, so a task can't install packages or read a page. An administrator reads "Tasks
can't reach the internet: no sites are allowed yet." there instead, with **Allow sites**, which opens **Internet
access** in **Settings**.

When the model a new task would use didn't pass its last check, or its server isn't answering, the same place says so
before you send: "The model … didn't pass its last check: a task with it may fail." or "The model … isn't answering
right now: a task with it fails at once.", and advises choosing another model or asking an administrator to check
it. An administrator gets **Check it** instead, which opens that model's check in **Settings** › **Models** and runs it.

On the Workstation, the agent can search the web when the installation's internet access allows it: ask, for example,
"find the current Node.js LTS version and give the page you found it on". It searches with the tools in its environment
(Wikipedia for facts, then a web search) and then reads the pages it picks. A search site sometimes answers with a page
asking it to prove it's a person instead of results; the agent says so rather than trying again. If it can't search, ask
an administrator to allow the search sites in **Internet access**.

## Follow the work
The run status in the header, beside the task's title, says what is happening in plain words:

| Status | Meaning |
|---|---|
| **Ready** | Nothing is running; send a message to start |
| **Sending…** | Your message is on its way |
| **Not sent. …** | Your message didn't reach the task; it says what happened and what to do. Your text stays in the message box to send again. When the environment couldn't start, it stays in the conversation instead, with its files: choose **Send again** or **Dismiss** there |
| **Starting…** | The environment is starting for your message, including while one of your own idle environments closes to make room. It takes a second or two on a quiet computer, and up to a minute or more on a busy one |
| **Working…** | The agent is working; the elapsed time is shown |
| **Waiting for a free slot** | The installation is busy; your run starts when an environment is free. The header says "Waiting…", and the line above the message box how many are ahead. Tasks that watch something keep their place, so if it takes long, ask an administrator |
| **Preparing this environment. Your message goes as soon as it's ready. This can take a few minutes.** | After an update the installation prepares its environments anew. You don't have to do anything; **Cancel** takes the message back |
| **Waiting for one of your own tasks to finish. You have as many running as allowed.** | An administrator sets how many tasks one person may run at once; this one starts when another of yours ends |
| **Waiting for the workspace** | Another task is using the workspace; your run starts when it is free |
| **Done**, **Stopped**, **Failed: …** | The run ended; a failed run says why |

While a run is under way, starting and waiting included, a small pulsing dot sits before the status, and the browser
tab's title starts with "●". Once the run has started, the task's item in the sidebar shows the same dot.

If the environment stops unexpectedly, the status line says so beside the run's status, for example "Environment
stopped 2 times; restarting in 15 s", and counts down while it is replaced. If it keeps stopping, the installation
stops replacing it; send a message to try again, and the run carries on where it was.

While the agent works, each thing it does appears as one line in plain words, such as "Read …" for a page or a file,
"Edited …" or "Ran a command: …", with a mark when a step failed or was interrupted; a command that didn't succeed
says so. A line appears as soon as its step starts, with a small turning mark while it runs, and then says how long it
took. A command's output is there once the command has ended. Point at a page's line for its whole address, and select a line to see its output and **Details**. When the
run ends, its lines fold under one line such as "Worked for 2 s · read 2 pages, ran 1 command"; select it to see them
again. A line you opened yourself stays open, and so does its group. The answer itself is shown as formatted text, with code blocks and tables.
One command may take two minutes, or up to ten when the agent asks for it; then it is stopped, with everything it started.
For work that takes longer, such as a big build or a long test, ask the agent to run it as a
[watcher](watchers-and-task-messages.md): it goes on after the agent's turn, and wakes the task when it ends.
The last line says what the agent is doing now and for how long. While a step runs it names the step, such as
"Reading README.md…" or "Running the tests… · 12 s". While the model thinks before its next step, it says "Thinking…",
such as "Thinking… · 92 s"; when the model shares its thinking, it shows under that line as it comes, and selecting the
line folds it. Once the model starts writing, its thinking folds to a line such as "Thought for 12 s"; select it to
read the thinking again. A model that has not started answering after 10 seconds says "Waiting for the model to start
answering…", with its time too.

The transcript follows new output while you are at the bottom. If you scroll up to read, it stays where you are, and
**Jump to latest** takes you back.

Each of your messages has the time under it when the agent got it. A message that waited shows when it went, not when
you typed it. Each answer ends with when and how: "Answered 10:47", "Stopped 10:45" or "Failed 10:45". The times are in
your own time zone; one from another day names the day. Point at a time, or move to it with the keyboard, for the whole
moment.

Under the answer, a short line says what the task wrote ("No files changed" when it wrote nothing). "What changed
couldn't be read" means that the files are there but the list of them didn't come: **Try again** asks for it. Point at the line for
how long the task took, its steps, the commands it ran and the tokens it used. When it wrote one file, the line names
it, and **Open** shows it in the files panel. When it made two files the panel can show, such as a chart and a
brief, a button opens each (**Open the chart**, or the file by name); otherwise **Open changes** opens the
**Changes** tab, and never both. After a test changed, **Run all the tests** puts that request in the message box for
you to send. The status
says **Done**; point at it for how long it took. A failed task says what went wrong and what to do
next, such as sending a message to try again. If it says the model spent its whole output limit thinking and wrote no
answer, send the message again: this is often a one-off. If it keeps happening, ask your administrator to raise the
route's **Max output** above its current limit in **Settings**, **Models**.

## Stop a run
While the agent works, the send button becomes **Stop**. Choose it to end the current run at once. You can send another
message afterwards.

You don't have to wait on the page: a message, **Stop** and **Stop and send now** go through even if you open another
page, reload this one or close the tab at once. Keep the tab open in two cases, though other pages are fine: until a new
task has opened, and until a very long message (more than about 8,000 characters) is sent. If **Stop** or
**Stop and send now** fails after you left, a notice says so, with a link back to the task. A message that can't be
sent after you left is back in its message box, and a notice says so too.

You can also write your next message while the agent works: choose **Send after this** (or press Enter). It waits until
the agent finishes, in the **Waiting to send** block over the message box; if several wait, they go together as one
message, and the block shows them as the agent will get them. You can remove one with its ✕
until then. To change one, click it: it goes back into the message box with its files, and keeps waiting as
written until you send the edit, which then waits at the end of the line. If the agent finishes first, it gets the
message as written, and when you send the edit the page says so; send it again to make it a new message. To send
the waiting messages without waiting, choose **Stop and send now**: the run stops, as **Stop** does, and they go out at
once as the agent's next instruction; what the agent already did is kept. If the run fails or you stop it with
**Stop**, a waiting message isn't sent: the message box says so, with **Send again** and **Dismiss**. What you write after pressing **Stop** goes to the agent next. You see what waits in every tab and on every device of yours, also after a reload.
While the environment is starting, or while the task waits for a free slot, the message box says why it can't take a
message yet. While the task waits for a free slot, your message shows in the task with **Cancel**, also after a reload;
cancelling it takes it back and the task stops waiting. You can take it back until the agent has it. If the agent got it in
that very moment, the page says "It had already started."

## Long messages and long tasks
<!-- Tests: WEB-U-815, WEB-U-816, GW-I-640, CORE-E-044, CORE-E-047, CORE-E-049, GW-I-642, GW-I-643, E2E-LONG-001, E2E-LONG-003. -->
One message can hold 64 KiB of text: about 65,000 letters of English, or about 21,000 characters of Chinese or Japanese.
Past that, the page says so beside the message box, "The message is too long", and sends nothing; your text stays in the
box while the page is open. Shorten it, or attach it as a file, which the agent reads piece by piece.

A text within that limit can still be more than the model takes in, for example a long list of numbers. The task then stops
with "The conversation is too long for the model" and says what helps. Your next message is answered as usual.

A task can go on for days and weeks. A model reads only so much at a time, so from time to time the earlier part is
summarised, and the transcript says **Earlier steps summarised**. That changes what the model reads, not what is kept:

- The transcript still shows everything, from the first message on.
- What you wrote is kept word for word in a file the agent can read, and the summary tells it where. A very long result of a
  command is kept there with only a part of its text.
- After a summary the agent may need a hint to look something up. If an answer seems to miss something you said, ask it to
  look in the task's history. If you change your mind about something, say so in a new message: the later one counts.

After weeks of work a task can grow too long to go on. It then says "The task's environment ran out of memory" or "This
task has grown too long for the agent to go on with it". Start a new task in the same workspace: the files are still
there. An administrator can give the environment [more memory](../admin-guide/settings-environments.md), which helps
with the first of the two. In a very long task, ask the agent now and then to write what matters into a file, so that a
new task can go on from it.

## Go back to an earlier point
From 18.7. When a provider refuses a message, everything the agent has read so far goes with every further one, so the
next is often refused too. You don't have to start again: go back to before the words it minds, and go on from there with
your files as they are. It also helps when a task has taken a wrong turn.

- Under an answer, **Continue from here** leaves out everything after it. Under a message that failed or was stopped, **Go
  back to before this message** leaves out that message, and puts its text and files back into the message box. When it is
  refused once more after that, the button is **Go back further** and takes the answer before it along.
- A question comes first. It says how many messages and which answers go, what the agent forgets that it did, for example
  in a connector, and what stays. Nothing is undone: your files, and whatever the agent sent or changed elsewhere, stay as
  they are.
- What you left out folds to one line, **The agent doesn’t see this**. Open it to read it. **Bring back** puts it in its old
  place, and what you wrote since stays.
- You can't go back while the agent works, while a message waits, on a helper's task, or to before the start of helpers
  whose team hasn't ended. The button is then off and says why.
- After a refusal the agent is told not to open again what it had just read, unless you ask for it. Long results of a part
  you left out can stay as files in the task's workspace, where the agent could still find them.

## Change the model, the environment or how much the agent thinks
The task's **Model** and **Environment** are small pickers in the task header, right of the title and the run status.
Each opens its choices below it. A new model applies at once. A new environment asks you to confirm the switch first,
just under the header; it keeps the task's files and history, and running processes in the old environment stop.

**Thinking**, beside them, sets how much the agent thinks before it answers: a lower level answers sooner and costs
less, a higher one works more carefully. It lists the levels the task's model allows, such as low, medium and high,
with the model's default marked; a model that takes no level shows no Thinking choice. You can also choose it on a new
task, before you send. The task keeps your choice. If you change the model and the new model has the same level, it
stays; otherwise the task goes back to the new model's default, and a line under the header says so. Your
administrator decides which levels each model allows; the usage pages show the reasoning tokens a higher level uses.

You can change them between runs, not during one. During a run a picker is muted and says what to do, for example
"Stop the current run before changing the model." A choice the task's agent profile makes is muted too, and reads
**Set by the agent profile …**.

## Notices in a task
Some events appear as a short notice in the transcript:

| Notice | Meaning |
|---|---|
| Switched to … (… unavailable) | The model was unavailable, so the agent continued on a fallback model your administrator set up |
| Earlier steps summarised | A long task was summarised so the model can keep working on it. Nothing you wrote is lost: see [Long messages and long tasks](#long-messages-and-long-tasks) |
| Resumed after the environment restarted | The environment was replaced; the agent continued from where it was |
| The agent couldn't reach … | The agent tried to reach a site that it may not reach. The notice says why: most often the site wasn't on the installation's list of allowed sites. It stays with the task, so you also read it when you open the task later. An administrator sees it under Settings › Internet access, **Recently refused**, and can allow it there |
| The run stopped: this workspace went too far over its storage quota. … | The workspace is full. Your next message still goes through: ask the agent what can go, and say what it may delete. Watchers, channels and other tasks start no run here until there is room; what a watcher reports meanwhile waits above the message box, and goes to the agent then |

When the model server has a brief problem, the agent tries again by itself. While it works, its steps say what
happened in plain words, for example that the model took too long to answer and the agent is trying again. Once the
task is done, a retry that worked is only counted in the steps' summary line (such as "the model was slow, retried
twice"); open the steps for any other reasons in words, with the technical codes after "Details:" for an
administrator. A problem that stopped the task is said below it.

A model server that is busy, because others use it too, is waited for: the steps say "The model server is busy; trying
again in … s", and count down. The agent waits two minutes at most for one step. If the server asks for a longer time,
the agent stops at once and the page names that time.

When the model server stays away, or refuses the key, the agent stops and the page says why. Nothing keeps asking by itself.
Once the model answers again, press **Try again** under the last message: it asks once. The agent then also sees whatever
came in meanwhile and has no answer yet, such as a watcher's reports. A message of your own, or the next report, does the
same.

## When the server restarts
If the installation's server restarts while you have a task open, the page says "Reconnecting to the task…" and
carries on by itself once the server is back: nothing is lost, and you don't need to reload. A step that was waiting
for the model's answer starts over, because that answer is lost with the restart. While the step works, it says
"The connection to the server dropped for … s, so the model was asked again and this step started over." Once the task
is done, its summary line counts it ("the connection dropped, retried once"). With a model that thinks for minutes,
those minutes are spent again; an administrator can see, before restarting, how many tasks would be affected.

If the server gives no answer at all for 8 seconds, a notice says so and offers **Reload the page**. It goes by itself once
the server answers again. If it stays, reload: your browser then shows what is wrong, for example that it doesn't trust the
server's certificate any more, which an open page can't show. A message you haven't sent yet is still there afterwards.

A page left open can also be cut off while the server runs, for example when the server's certificate was renewed: new
output still arrives, but nothing you press gets through. After about 3 seconds the page says "The server is running, but
this page can’t reach it any more.", and **Reload the page** stands where **Try again** or **Stop watchers** was. Reload
it, and accept the certificate again if your browser asks.

## Running without a GPU
A local model on a computer without a suitable GPU works, slowly: the model server runs it on the processor. Measured on
a CPU-only Linux computer with the install's default small model (qwen3:4b on Ollama), each step of a task, one model
call, took 1½ to 5½ minutes: the model thinks before it answers, at about 7 to 12 tokens a second. A short first task
(write one file) took about 7 minutes.

- What works: single tasks, slowly. Keep them small and run one at a time: the model answers one request at a time,
  so tasks wait for each other.
- What doesn't: helpers, and the desktop. A lead task and its helpers need many calls, one after another, and a
  team's work takes hours. A desktop task needs a call for every look and action; its first look took over 4 minutes.
- The check says so: **Check** on such a route ends "Verified, but slowly", with the model's speed.

For helpers or the desktop, use a computer whose GPU the model server uses (on a Mac with Apple silicon, Ollama uses
its GPU), or a hosted model.

## Delete a task
Open the menu beside a task in the sidebar (the three dots), or the … menu in the task header, and choose **Delete task**.
It asks you to confirm, saying that the task is deleted for good and the files in its workspace stay. Deleting stops
its environment; from the header, the page then goes to a new task.

Deleting a task can't be undone. It is gone at once: a page still open on it says so, and its link no longer opens it.
Within a few minutes its conversation, its outputs and its saved changes are removed from the server too.

The workspace and its files stay, under the workspace's name, even for a task that made its own workspace when it
started. Delete the workspace separately if you no longer need it ([Workspaces](workspaces.md)).

What stays after a delete: posts the task made in a channel (they belong to the channel, shown as by "a deleted task"),
and the number of model tokens it used, which still counts towards your usage.
