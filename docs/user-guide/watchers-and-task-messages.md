# Watchers and task messages: a task that waits, and tasks that talk
<!-- Tests: WEB-U-569, WEB-U-570, WEB-U-571, WEB-U-572, WEB-E2E-160, WEB-E2E-161, WEB-E2E-336 to WEB-E2E-339, WEB-E2E-360 to WEB-E2E-363, GW-I-413 to GW-I-422, GW-I-605, GW-I-606, GW-I-596, WEB-U-808. -->
From 18.5.

A task's agent works while a run goes on, and a run ends when the agent has answered. Two things let a task go on
without you typing: a watcher, which wakes the task when something it waits for happens, and task messages, which
let one of your tasks ask another.

## A task that waits: watchers
Ask in words, for example "Keep an eye on the support chat on the desktop and answer each new message". The agent
writes a small script that checks for what you asked about and starts it as a watcher. Its run then ends, and the task
is idle. Each time the script reports something, the task wakes with that report as its next turn: the agent reads it,
does what it should, for example answers in the chat, and goes idle again. Nothing is spent while nothing happens.

- In the transcript, each watcher's start says **Watcher … started: …** with its number (w1, w2…) and its command; a
  wake shows as a message from **Watcher …**, never as yours. When a watcher ends, the transcript says why: it exited (and the agent was told),
  the agent stopped it, you stopped it, or the task's sandbox ended.
- While watchers run, the task's header says **Watching: …** with how many there are and their commands, as soon as
  the step that started them is done. On a phone it says only how many;
  tap the words to see the commands. **Stop watchers** stops them all. Stopped while the agent works, they stay in that list until its step is done.
- What a watcher reports during a run waits in the environment until that run has ended; the page doesn't show it before.
  Then it goes to the agent as the next turn. If it still has to wait, for example behind another watcher's report, the
  waiting list says **Goes to the agent when it finishes: …** with the watcher's name and the first words of what it
  printed, and **Cancel** drops it. If the environment is lost during the run, the agent is told which watchers went with
  it, but what they had reported in that run is gone. A watcher's wakes that wait together go to the agent as one turn, so they are one line that says how
  many reports it holds, and its button drops them all. Those of a watcher that was stopped are dropped. While you have
  taken over the desktop, they wait until you hand it back, and the line says so.
- When a model's provider refuses what a run has to read, what a watcher reports next waits instead of starting a run that would
  be refused as well (from 18.7). One line over the message box says how many reports wait and shows the newest: **Send
  them now** lets them go, **Cancel** drops them. They also go once a run of the task has ended well, or when you
  [go back to an earlier point](tasks.md#go-back-to-an-earlier-point). If very many wait, the agent gets the newest and is
  told how many older ones were left out. After any other failure, for example while the model's server is away, nothing
  waits: the next report starts the next run. A report whose own run failed isn't sent again by itself: write to the task
  to have it answered.
  Reports that wait still go to the agent after you press **Stop**, one after the other, once it has done what you write
  then. **Stop watchers** ends the watchers and drops what they still have waiting; **Cancel** drops one line. If the
  task's environment can't start, a report isn't sent, and the task says so.
- A watcher that prints a lot doesn't flood its task: it wakes it once in 10 seconds at most, with up to 20 lines, and says
  how many more were left out. So let it print only what matters, and keep the rest in a file.
- Each answer to a report has its full time, 30 minutes unless your administrator set another. Shortly before the end the agent
  is told, so that it can save its work and say what is left. One command that takes all of the remaining time is cut all the
  same: then the task says "This answer reached its time limit". The watcher goes on. The report that was being answered isn't
  sent again, so its work stays where it stopped until you write. What the watcher reported meanwhile, or reports next, starts
  the next answer. While it has nothing to report, nothing starts by itself.
- Each line must leave the program at once. Many programs hold their output back while it goes to another program and not to a
  screen: `grep`, `sed`, `awk`, `jq` and most programs in C or Perl. Such a watcher runs, and its task hears nothing. The agent
  is told this when it starts one; Python is set up for it already.
- A task runs at most 3 watchers at once. A watcher runs until it ends by itself, or you or the agent stop it, for days if
  need be: neither idle time nor the longest environment life ends its sandbox. Deleting the task stops them for good.
- While a watcher runs, its task also keeps its workspace. Another task on the same workspace waits until the watchers have
  ended, so start such a task on a workspace of its own, or stop the watchers first. The same holds in a team: helpers that work on the
  lead's own files wait while the lead watches. Helpers with their own copy don't.
  The lead is told as it starts such a helper, and can give the helper a copy, or stop its watchers if their work is done.
- When the sandbox ends while watchers run, the task wakes once with a message from the first of them saying which watchers
  stopped and why, and the agent starts them again in a new sandbox. So it is when the sandbox stopped unexpectedly or was
  gone after a restart of the server's computer, when an administrator stopped it, when you changed the task's environment,
  and when it was ended as its workspace is over its quota. After **Stop watchers** or a delete nothing wakes the task.
- Your administrator bounds how many times an hour a task's watchers may wake it (60 by default); past that the task is
  told once, and later wakes are dropped until the hour has passed.

### A key your watcher needs, such as a chat bot's token
A watcher that signs in somewhere needs its key again whenever it starts in a new sandbox. What it held only in memory is
gone then, and the agent has to ask you for it each time. If you want it to go on by itself, ask the agent to keep the key
in a file in the task's workspace, readable by its own user only, and to start the watcher again from it when the task is
woken. Know what that means before you say yes:

- Whoever can open the workspace can read the key and use it: people you share the workspace with, and the agents of
  every task on it.
- Use a key made for this one purpose, such as a bot's own token, never your own password. It must be one you can revoke;
  revoke it when you no longer need the watcher, or if somebody else may have seen it.
- A key under Settings › Keys can't be used here: it goes with the requests of a run, and a watcher isn't given it.
- The task a watcher wakes does work with your keys, as any run of yours. Give a task that answers strangers only keys
  that may do little (see [Keys for web services](keys.md#what-a-task-shows)).

## Tasks that talk: task messages
A task's agent can list your tasks and send one of them a message, with files from its workspace attached as your own
uploads would be. Ask in words, for example "When a quote request comes in, ask the Sales quotes task for a price and
send them the customer's photo". The agent finds the other task's id with its task list and sends to that id.

- The message becomes the other task's next turn; if that task is working, it waits for the run's end. It shows as
  **From task** and the sending task's title, never as yours, and the agent is told it is another task's message, not
  your instruction. Attached files are in its `uploads/` folder, as yours would be.
- The sending task's step reads **Messaged another of your tasks**; the answer, if the other task sends one back, is
  the sender's next turn, marked the same way.
- A task reaches only your own tasks: never another person's, even in a shared workspace, a deleted task or a helper.
  A helper can neither list nor send: it works for its lead.
- Tasks can pass 3 messages back and forth in a row; the fourth is refused until you write to one of them or a watcher
  wakes it, so two agents can't keep each other busy without you.
- When it is an answer that is refused, the task that asked is told that none comes and why, so it can tell you what it
  has and what is missing instead of waiting. Write to it to go on. It is told the same way when the other task can't answer:
  its run failed or was stopped, its environment didn't start, or you cancelled the question. Otherwise a task that got
  your question may answer later or not at all.
- Your administrator bounds how many messages a task may send in an hour (60 by default), and can turn task messages
  off.
