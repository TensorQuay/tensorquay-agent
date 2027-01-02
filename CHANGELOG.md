# Changelog

Each release of TensorQuay Agent, newest first. A fix release changes no capability, migration or protocol,
unless its first lines say so ([DEV-PLAN §7](docs/DEV-PLAN.md)).

## 18.7.1 (3 January 2027)

### Fixed

- **A conversation no longer disappears when an answer names the same file twice (WEB-U-985, WEB-U-986).** The page said "This
  panel could not be displayed." in place of the whole conversation, also after a reload. Nothing was lost: with this release
  such conversations show again. And should one answer ever fail to show, it now stands there as plain text, and the rest of
  the conversation stays.
- **An agent with nothing to say no longer ends red (CORE-E-081 to CORE-E-084, CTX-U-046, RT-I-160, WEB-U-955, WEB-U-956).**
  A watcher woke the agent, there was nothing new, the agent said nothing, and its task stood there as failed: "The model
  answered with nothing". Now the agent is asked once more, in words. If it still says nothing and has done its work, the run
  is done, and the page says in one line that it finished without an answer, or after a watcher's report, without a closing
  message. Where somebody waits for words, such as a team's lead, a channel or another task, and for a message on which the
  agent did nothing at all, there are now three tries instead of two before the run fails.
- **A new model route with the protocol Messages uses the provider's cache (WEB-U-964).** Caching was off unless somebody found it under **Advanced**,
  and then every step of a task paid for its whole history in full. In our trial with two real models 77 to 89 % of the input came
  from the cache once it was on.
- **The check of a model route you have already says when it doesn't use the cache (WEB-U-965).** For a route with the protocol
  Messages, **Settings** › **Models** › **Check route** now says that each step pays for the whole history again, and one button
  fills in **Cache control blocks** for you to save. If the server refuses them, the next check says so and leads back.
- **Many open windows no longer make the page say that the server can't be reached (WEB-U-960 to WEB-U-963).** Without HTTPS a
  browser keeps six connections to one address, and every window with a task held one for good. From the sixth on a task's run
  went on in the page, but nothing else got an answer. A window out of sight now lets go of its connection and goes on from where
  it was when you look at it. With more than five side by side, the page says what helps: closing one. And where the server is
  only slow while a run goes on, it says that your agents go on working.
- **What a watcher reported is no longer lost when the task's environment can't start (GW-I-848, GW-I-849,
  GW-U-390, WEB-U-950, SBX-F-060, SBX-F-062).** If the computer was busy, out of space or just restarting at that
  moment, the report went with the failed start: the agent never read it, and nobody was told. After a restore from a
  backup a watcher in a microVM was gone without a word. Now the report waits and is tried again by itself: every half
  minute at first, later every quarter of an hour, and at once when the environment runs again. The page says since when
  it waits and when the next try comes. The agent reads it once, and no model is asked meanwhile. If you stop the
  watcher, its waiting reports go with it. A report that several environments took and lost is not tried for ever: its
  row then says that it wasn't delivered.
- **An agent team and a channel go on by themselves after such a failed start (GW-I-846, GW-I-847).** The word that
  wakes an agent for its team's reports or a channel's messages could be lost in the same way, and then no later message
  woke it either. Now it is tried again like a watcher's report.
- **A helper whose environment doesn't start keeps its brief, and its lead is told (GW-I-840 to GW-I-845, GW-I-850,
  GW-I-851, WEB-U-930, SBX-F-059).** Such a helper read as working for good, its lead heard nothing, and when you wrote
  to it, it started without knowing its work. Now the page and the lead agent say that it couldn't start, and the next
  message to it, yours or the lead's, starts it with its brief first.
- **A helper does what its lead asks (PROMPT-U-037, RT-I-162).** The lead's brief reaches a helper in the kind of block that marks
  content from outside, and every agent is told to take nothing in such a block as an instruction. Some models kept to that
  so strictly that the helper refused its work. Now a helper is told that its lead's words are its assignment, while
  anything the lead quotes from elsewhere stays content to read. Found on 2 January 2027.
- **A helper that hasn't worked yet says what became of it (WEB-U-969, WEB-U-970, GW-I-872 to GW-I-875, GW-I-879,
  GW-I-880, GW-U-409).** One that was still getting its copy of the files, or whose copy had failed, read "Ready" and
  "Send a message to begin", and one that was stopped alone said that its team had stopped. Now its page says that the
  files are being copied, or why it couldn't start and what to ask the lead for. A message you send to a helper no
  longer reaches it before its brief from the lead. One that was brought back and fails again says so too, and once its
  team has ended the page no longer promises a brief. Found on 1 January 2027.
- **One file no longer fails a helper's whole copy of the lead's files (GW-U-400 to GW-U-408, GW-U-411, GW-I-876,
  GW-I-877).** The lead goes on working while its folder is copied. A file that became a link at that moment, one that
  can't be read or one with a very long name ended the copy, and the helper couldn't start. Now such a file is left out,
  and the helper reads in its first message how many are missing and a few of their names. Files with long names are
  copied. A copy of which nothing came over, or whose disk refused once, counts as failed. If a copy still fails, the
  lead reads that it can start the helper again, or on its own files. Forks of a workspace gain from it too; what one is
  without is in the server's log.
- **Programs and scripts still start in a copy of a workspace (GW-U-410, GW-I-878).** In a helper's copy of the lead's
  files, and in a fork of a workspace, a file lost the mark that it may be run: a build's `./gradlew` or a tool of the
  project's packages answered "Permission denied", and Git showed such files as changed. A copied file now keeps its
  permissions, so a key that only its owner may read stays so too. Copies in microVMs always kept them. Copies made
  before this version stay as they are.
- **A model server's address copied without `/v1` is put right with one click (GW-U-359 to GW-U-361, WEB-U-931,
  WEB-U-932, WEB-E2E-397, WEB-E2E-398).** Some tools leave `/v1` out, and an address copied from there failed here
  without a hint. Now **Check** looks there once, and if the server answers, one button fills in the right address.
  Nothing changes until you save. Found on 31 December 2026.
- **The agent no longer takes back what it said about a picture (CORE-U-122, CTX-U-047).** A picture or a sound goes to the
  model with its own message. One message later the model read only the file's name, and some then wrote that they had never
  opened it and that their answer should be disregarded. Now the earlier message says that the file was shown, and how to see
  or hear it again.
- **A busy model server no longer ends a run after five seconds (CORE-E-091 to CORE-E-098, CORE-U-120, CORE-U-121, WEB-U-958,
  WEB-U-959, WEB-E2E-406).** When others keep the model server busy, the agent now waits for it: as long as the server asks,
  or else a little longer each time, two minutes at most for one step. The page says that the server is busy and counts
  down to the next try; before, it said that it waited for the model to start answering. If the server asks for a longer
  time than that, the agent stops at once, and the page names the time. With a fallback model set, that one is asked as
  early as before.
- **A model server that is alive and writes nothing no longer holds a task for half an hour (CORE-E-085 to CORE-E-087,
  CORE-E-089, CORE-E-099, CORE-E-100, LLM-U-068, RT-I-161, WEB-U-957).** Some servers keep the line open with signs of
  life and never write a word. Such a request is now cut ten minutes after the model's **First response within** time and
  sent once more; if that one brings nothing either, the run ends and the page says why. With a fallback model set, that
  one is asked at once, also after a summary that such a server left unanswered. Where the run's own time ends after such
  a cut, and at least half of it passed without a word, the page names the silent server, not the time limit. After two minutes
  without a word the page says that the model may be thinking or writing, and that you can wait or stop. A model that
  thinks in sight or writes a long call is never cut by this. One that thinks for longer than that without showing it
  needs a longer **First response within**. Not covered yet: a server that stops writing in the middle of an answer and
  goes on sending signs of life.

### Changed

- **The server's sign of life on a task's event stream is an event now, named `alive` (GW-I-007, GW-I-867, WEB-U-728,
  WEB-U-962, WEB-U-968).** It was a comment, which a browser never shows its page, so the page couldn't tell a quiet
  task from a dead connection. It comes at least every 15 seconds, also where `stream_keepalive` is set longer, and has
  no number. A program of yours that reads the stream can pass over it like any type it doesn't know.
- **A run that nears its time limit can finish properly (CORE-E-073, CORE-E-074, CTX-U-048, RT-I-134, GW-I-760, GW-I-761, WEB-U-966,
  WEB-U-967, WEB-E2E-407).** One run may take 30 minutes. Only the page said when that time was nearly up, so the agent was cut in the middle of
  its work. Now the agent is told too, once, and can save its work and say what is left. The page says it in minutes, and that it
  is this answer that reached its limit, not the whole task. While a watcher runs, it also says that the watcher goes on and that
  its next report starts the next answer. The guides now name the limit, and say that changing it ends the environments that are
  running, with their watchers.

## 18.7.0 (2 January 2027)

This version changes the database (migrations 0120 to 0124) and the protocol (revision 19). Back up first: the way back to 18.6
needs that backup. The [upgrade notes](deploy/README.md) say what else to know. Everything that 18.6.7 brought, below, is in this version too.

### Added

- **Go back to an earlier point of a task (ADR-0048; GW-I-578 to GW-I-585, WEB-U-736 to WEB-U-741, WEB-U-755, WEB-E2E-386 to
  WEB-E2E-390).** When a provider refuses a message, everything the agent has read so far goes with each further one, so the
  next is often refused too, and a long task was lost. Now **Go back to before this message** leaves that message out and puts
  its words and files back in the box, and **Continue from here** under an answer leaves out what came after it. A question
  first says what goes and what stays: your files, and whatever the agent did elsewhere, stay as they are. What was left out
  folds to one line, and **Bring back** puts it in its old place.
- **The agent's answer shows its pictures and files (WEB-U-760 to WEB-U-767, WEB-E2E-249 to WEB-E2E-251).** When an answer names a
  picture in the task's workspace, you see the picture there; a report or a table shows as a card with its kind and size.
  Choose one to open it in the Files panel. This works in old answers too. If a file was changed after an answer, the
  answer says so and doesn't show the newer picture beside its old words. Pictures from the internet are still never
  loaded.
- **The agent shows you its screen (TOOL-U-177 to TOOL-U-180, TOOL-U-193, RT-I-106, PROMPT-U-036, WEB-U-241).** In a Desktop
  task, ask how something looks now, for example a form before it is sent: the agent saves its screen as a picture in the
  workspace and shows it in its answer. Password fields of the window in front are covered; where one can't be covered for sure,
  nothing is saved and the agent says why. The picture is a file like any other, so everyone who shares the workspace can open
  it, and it stays until someone deletes it. It is left out of a Git repository, unless that repository takes pictures in, which
  the agent then says. A run saves at most 50.
- **Try again after the model wasn't reached (WEB-U-900, WEB-E2E-389).** When the model server is away, or refuses the key, the
  agent stops and the page says why; nothing keeps asking by itself. **Try again** under the last message asks once, and the
  agent then also sees what came in meanwhile, such as a watcher's reports.
- **A message can be taken back until the agent has it (GW-I-595, WEB-U-895, WEB-E2E-295).** **Cancel** was there only while a
  task waited for a free place, not while its environment started. Its words go back into the box.

### Changed

- **A long task starts faster and takes less memory (GW-I-645, GW-I-658, GW-I-659, RT-I-119 to RT-I-125, CTX-U-035 to
  CTX-U-042).** At each start the agent loaded a task's whole history, and in a very long one that took long and could end it
  for lack of memory. Now it loads the task from its last summary on. The history file, in which the agent looks things up,
  still holds everything that wasn't left out. A message to a task of a million events took 2 to 4 seconds to be accepted, and
  now needs only a few of them.
- **A watcher's reports wait after a run whose content the provider refused (GW-I-596, GW-I-736, GW-I-737, WEB-U-808,
  WEB-U-814).** Each report started a run that was refused again. They now stand in one row above the message box, with **Send
  them now**, and go with your next message.
- **The page shows which watchers run now, also during a run (GW-I-634, WEB-U-809).** For an agent of a team or a channel whose
  runs fail, it also says when the agent tries again by itself (GW-I-635, WEB-U-811).
- **What the agent read is in the task's menu (WEB-U-902, WEB-E2E-384).** In a Desktop task that had loaded instructions, a
  fourth tab, **Context**, cut off the name of **Screen**, in some languages completely. Every tab beside the talk now shows its
  whole name, and `AGENTS.md` and the skills are under **What the agent read** in the **⋯** menu.
- **A task with many large pictures needs much less memory on a phone (WEB-U-890, WEB-E2E-385).** The page held every picture of
  the talk whole; now it holds small copies, made beside the page, and loads the whole one when you open it.

### Fixed

- **A task opened while its environment starts no longer says "Done" beside your waiting message (WEB-U-954).** On a slow
  computer, a page opened at that moment could say so for some seconds, until the task's history was there. Now it says
  "Starting…", as the page that sent the message does. Nothing was ever lost. Found on 1 January 2027.
- **`deploy/upgrade.sh` upgrades an installation as the installer leaves it, also from a new folder (INST-U-061, INST-U-062,
  INST-I-010).** It refused two installations with "This script upgrades an installation with one Compose file": one made with
  18.6.0 or later whose web container was still the first one, which names a file that only the installer's first start uses;
  and one upgraded before from another folder than it was installed from, whose database container names the earlier folder.
  Nothing was changed by the refusal. Run from the new release's checkout, as the guide says, the script now goes on.
- **After an upgrade, tasks in microVMs wait until their environment is ready (GW-I-745 to GW-I-750, GW-U-353, WEB-U-912).** The
  gateway builds each environment's file system anew, which takes a minute or a few. Until then every message to a sleeping
  task was refused, and a new task was made in Docker and stayed there. Now the message waits, the page says that the
  environment is being prepared, and it goes by itself. On an installation with microVMs only, the environments stayed
  refused until an administrator pressed **Check the image now** for each; now they stay offered, and are checked again by
  themselves. After that press the list also shows the new verdict without loading the page again. **Status** and
  **Overview** say meanwhile that new tasks wait, not that they can't start (WEB-U-915). A busy disk no longer fails such
  a build: its last steps have more time, and after a timeout it is tried once more by itself (SBX-U-033, GW-U-355). Nobody waits
  for an image that its check refused (GW-I-755), nor after a restart for one that is there and only slow to read (GW-U-356).
- **Looking at an old task no longer starts its sandbox (GW-I-598, GW-I-660, WEB-U-765, WEB-U-826, WEB-U-827).** On microVM
  installations the page asked by itself for a sent picture, for the last run's changes and for the open file list. Each time
  you opened an old task or came back to its tab, that started its sandbox again, and it could take another task's place.
  Now only your press does: an old task's last answer offers **Press to see which files changed**, and a Files panel you had
  left open offers **Show the files**. What the page already shows stays there when the task goes to sleep.
- **A site refused to the agent stays told, with its reason (GW-I-721 to GW-I-725, WEB-U-880, WEB-U-881, WEB-E2E-378).** Only
  someone who had the task open at that moment read that a site was blocked; opened later, the task showed just the command's own
  error, often "403". Now the task keeps it, under the turn it happened in. It also says why: the site wasn't on the list,
  internet access is turned off, it is an internal server. Before, it always blamed the list. A key sent over plain http is told
  too. Tasks from before the upgrade have no such lines.
- **An environment that doesn't start says why, and who can help (GW-I-636, WEB-U-822).** Only a page that was open just then
  was told the reason, and a restart of the server lost it. Now it stands with the message that waits, wherever and whenever you
  open the task.
- **On a phone, every button of a task can be hit with a finger (WEB-E2E-381).** Menu, Files, the model's choice, Add and Send
  answered only within 36 pixels; now it is 44, and the message box stays as low as it was. The header keeps its two rows when a
  Desktop task opens over a slow line (WEB-U-901).
- **A team's budget also counts an answer that ends while a helper is being started (GW-I-854, GW-I-855, GW-U-394).** When that
  answer took the team over 80 % or 100 % of its budget, the count and the helper's start could wait for each other. The
  database then ended the count, the answer's tokens were missing from the team's budget and from your usage, and the team ran on
  until a later answer. Now the two no longer meet, and a count the database ends for such a reason is made again.
- **A watcher's report counts once towards the hour's limit (GW-U-352).** One that arrived just as its environment connected
  again was delivered once but counted twice, so the limit came one report early.
- **An open page preview on a microVM says that it stopped once its environment rests (GW-I-675, WEB-U-889);** Reload wakes it.
  Before, the page's own questions kept the environment from its rest.
- **What you were reading stays in place when a task's page changes for the first time (WEB-U-823).** The turns were drawn anew,
  which lost the focus and a press that had just begun.
- **A long task that called many sites with keys stays quick while the agent answers (WEB-U-911).** The page looked for the place
  of each stored use again at every word of an answer, through all the steps of the task.
- **A second tab no longer says Done for a moment while your message waits (WEB-U-878).** It could, where the task has a long
  history and its environment was just started again; it now says Starting… until the run begins.

## 18.6.7 (1 January 2027)

A fix release for everyone on 18.6.6 who works with agent teams or with watchers. A team's helper says what it really
waits for, to its person and to the lead agent, and the tokens of a team can be Unlimited, the one new choice here.
And a watcher that ended because an administrator stopped its environment, or because you changed the task's
environment, is no longer gone in silence: the agent is told and starts it again. No database migration and no
protocol change (revision 18, as in 18.6.6). The [upgrade notes](deploy/README.md) say what a task gets with its next
environment.

Known limits, beside those of 18.6.5 below:

- It is the agent that starts a watcher again, not the server. If the model can't be reached at that moment, the watcher stays off
  until the task goes on.
- When an environment ends suddenly, what its watcher printed in the last moments can be lost: up to ten seconds, and longer while
  the agent is at work on an answer.
- After 60 reports in an hour the next ones are dropped until the hour has passed, and a crash in that time is told to nobody.
- A saved key works only while the agent answers, so a watcher can't use one. The agent is told so when it starts a watcher.

### Added

- **Tokens per team can be Unlimited (GW-I-852, WEB-U-951, WEB-U-952).** A lead task and its helpers stop once they have used this
  budget, and a long piece of work could use it up before its helpers had begun. Under **Settings** › **Limits**, **Tokens per
  team** now takes any number from 10,000 up, or **Unlimited**; the default stays 2,000,000. A change applies to the next team a
  lead starts. The team's time, being idle and a person stopping it still end it. A version that doesn't know Unlimited,
  such as 18.6.6, lowers it to 100,000,000 tokens when it starts.

### Fixed

- **A helper that waits says what it waits for, and a free Desktop no longer reads as a free slot (GW-U-340, GW-I-670 to GW-I-673,
  GW-I-758, GW-I-759, TOOL-U-190, WEB-U-840, WEB-U-841, WEB-U-924;
  [#344](https://github.com/TensorQuay/tensorquay-agent/issues/344),
  [#346](https://github.com/TensorQuay/tensorquay-agent/pull/346) by @francis-pro-ai).** A team's helpers showed "Waiting for a
  slot" whatever they waited for, so its person raised the limit for slots and nothing changed. Now the helper's page, **All
  helpers** and the lead agent say it: a free Desktop, its turn on the lead's files, or one of your own tasks. A helper that has
  its place says that it starts. You also see whose files each helper uses. If a helper is stopped at the helpers' share of the
  team's budget before it starts, the lead is told what it was waiting for.
- **A fetched page can't hide terminal commands in a link's address (TOOL-U-194, RUSTSEC-2026-0736).** The library that turns a web
  page into text (html2text, now 0.17.5) passed control characters in a link's address on. They went to the agent's model and the
  task's page, neither of which is a terminal. They are now percent-coded; ordinary addresses are listed as before.
- **One malformed message no longer ends the agent's reading of a Desktop's screen (G-05, RUSTSEC-2026-0740).** A program running
  on the Desktop could cut the agent off that way from what windows say about their buttons and text, until the environment
  started anew, or make the agent's process use far too much memory. Such a message is now ignored, and the agent goes on reading.
  Only tasks with a Desktop are concerned, and only programs in the task's own environment could do it. Published on
  29 December 2026.
- **The library behind that reading is up to date (RUSTSEC-2026-0752).** `zbus` is 6.12.0 now.
- **A watcher that an administrator's Stop or a changed environment ended is started again by the agent
  (GW-I-830 to GW-I-835).** Before, such an end stopped the task's watchers and nobody was told. The same goes for the rare case that an environment ends as
  its workspace is over its quota. Now the task wakes once, hears which
  watchers ended and why, and its agent starts them again in a new environment. An end by a person's hand is told even when the
  hour's wakes are used up, and an end that uses up the last of them says both. The question before an administrator's Stop says how
  many watchers run.
- **A watcher written in Python wakes its task at once (TOOL-U-198).** Its plain `print` was held back until 8 KiB were full, so the
  watcher ran and the task heard nothing. For other programs that hold their output back, the agent is told what to do when it
  starts a watcher, and that a saved key doesn't work in one.
- **A watcher's report of several lines arrives whole (RT-I-156).** The task could be woken with the first line alone and get the
  rest ten seconds later. A wake now waits 0.3 seconds for the lines that belong to it.

## 18.6.6 (30 December 2026)

A small fix release with one fix, for everyone on 18.6.5 whose tasks run in microVMs. A task in a microVM could be switched to a
Desktop, which no microVM can start, and then answered no message any more. Now the page refuses the switch and says why. No
database migration, no new setting and no protocol change (revision 18, as in 18.6.5). It works at once after the upgrade; the
[upgrade notes](deploy/README.md) say how a task that was switched goes on. The known limits are those of 18.6.5, below.

### Fixed

- **A task in a microVM is no longer switched to a Desktop, and the page says why (GW-I-743).** Desktops run only in Docker. A new
  task with a Desktop was already refused in a microVM, but a task that was there could be switched to one. Every message to it
  then failed as its environment started, and the page advised to send it again, which couldn't help. Now the switch is
  refused and the task keeps its environment. A message to a task that was switched before is refused with the reason and with
  what helps: another environment in this task, or a Desktop in a new task with a new workspace, which runs in Docker by
  itself where your installation runs Docker too. A task whose microVM runs goes on as before, also when an administrator
  turns its environment into a Desktop meanwhile (GW-I-744). The task's files and its conversation were never affected. Found on 29 December 2026 on an installation in use.

## 18.6.5 (29 December 2026)

A fix release, for everyone on 18.6.4. Before it we listed the product's functions one by one, tried many of those that
had never been tried on a real installation, and mended what turned up. A watcher's report no longer gets lost when the workspace is full or
a run has failed, an agent is told when a connector's call may have been done although its answer got lost, large workspaces
are copied without the server running out of memory, and what a run changed is shown also when it wrote thousands of files. Typing Chinese,
Japanese or Korean no longer sends or saves half a word. No database migration, no new setting and no protocol change (revision 18, as in 18.6.4). Most of it works at once; the
[upgrade notes](deploy/README.md) say what a task gets with its next environment.

Known limits:

- On a server under very heavy load, the changes of a run with thousands of files can still take longer than the 10 seconds a
  request may. The page then says that they couldn't be read, with **Try again**. And the server compares at most 5,000 files of
  a workspace: with more, the number of changed files can be too low; the **Changes** tab says so.
- An environment that starts well and dies each time, while a message waits, is started again and again. **Stop**, or **Cancel** on
  the message, ends that. 18.6.4 does the same.
- An agent that writes a whole file doesn't notice when somebody changed it in the meantime.
- In a microVM, many small writes spread over a large file (256 MB) reach only a fifth to a half of the computer's own speed,
  about 19,000 to 43,000 a second on our test computer. Large reads and writes are as fast as the computer. 18.6.4 does the
  same.

### Fixed

- **What others write reaches the agent marked as theirs (GW-I-683, GW-I-684, GW-U-348, GW-U-349, CTX-U-039).** A watcher's
  lines and another task's words now stand in a block of their own that the words inside can't close, as a web page's do. It
  makes it harder for a stranger's text to pass for yours; it can't rule that out. Give a task that reads what strangers write
  only what it needs.
- **A task that wakes by itself works with its own person's keys (GW-I-685).** A turn from a watcher, from another task or from a
  channel gets the keys of the person whose task it is, never those of whoever wrote the words.
- **The Desktop's reading of the screen uses a library without a known flaw (G-05, RUSTSEC-2026-0724).** With the version before, one
  message from another program on the same desktop could end the connection through which the agent reads what is on
  the screen. Published on 28 December 2026; `zbus` is 6.9.0 now.
- **A message sent again after it was cancelled goes out (WEB-U-873, WEB-E2E-377).** When the connection broke as you sent a
  message, it could arrive all the same and wait for its turn. If it was cancelled there and you sent the same words
  again, the box was emptied and nothing went out. Now they go out once, as a new message. Found on 28 December 2026.
- **Make a copy says "Copying …" while the copy is being made (WEB-U-876).** The note said that the workspace was copied when that had
  only begun. Found on 28 December 2026.
- **A full workspace's notice says who can make room (WEB-U-872).** It told you to delete files, which only the agent can do. Now it
  says to ask the agent, in all ten languages, and so does the guide. Found on 28 December 2026.
- **Changes no longer says "This run changed no files" when it can't know (WEB-U-871).** In a workspace with more than 5,000 files
  some aren't compared. When the run had changed one of those, the panel said that it had changed none. Now it only says
  that some files were not compared. Found on 28 December 2026.
- **A task goes on when its environment is ended again while it is still starting (GW-I-702).** An environment that stops during a
  run is replaced, up to four times in ten minutes. When something outside ended the replacement before it was ready, no
  other followed, and the page said "Working…" until you sent a message. Now that counts as one more stop, and the next
  environment goes on with the run. Found on 28 December 2026.
- **New task says which choice was deleted meanwhile (WEB-U-865).** With an agent profile or an environment that somebody had just
  deleted, the page said that it didn't recognise the reason. Now it names it and says to choose another, and no task starts
  without the profile you chose. Found on 28 December 2026.
- **A task whose model was deleted can go on with another (WEB-U-864, WEB-E2E-374).** The page said to choose another model, but
  the picker didn't open once the deleted one was gone from its list, on a task and on New task alike; a task was stuck
  until the model came back. The same went for an environment that is no longer offered. Found on 28 December 2026.
- **The Desktop's panel and the guide no longer promise that you can paste into it.** The text you had copied on your own computer
  never went along: `Ctrl V` pastes what was copied on the desktop itself. Now both say that nothing is copied between your
  computer and the desktop. Found on 28 December 2026.
- **Writing Chinese, Japanese or Korean: the keys of the input method stay with it (WEB-E2E-373).** In Safari, the Enter that
  takes the characters sent the message half written. In every browser it also saved a task's or a workspace's name as
  the letters typed so far, and opened the first match of a search. Now nothing is sent, saved, opened or closed by it.
  Found on 28 December 2026.
- **Text marked in a PDF is what gets copied (WEB-E2E-372).** When the mouse ended past the end of a line, the last line was
  copied as nothing, and an earlier one brought the next along; Firefox took other lines. Found on 28 December 2026.
- **A long name pasted into the search on Workspaces finds its workspace (WEB-U-863).** Over 100 characters the page showed an
  error with **Try again**, which couldn't help. Found on 28 December 2026.
- **All helpers shows each helper's true share (WEB-U-862).** From a team's second round on, the work of all rounds was
  measured against the last one alone, so that a share of 35% could read 100%. Found on 28 December 2026.
- **A limit opened again right after its save shows the saved value (WEB-U-861).** For a moment **Edit** still showed the old
  one. Found on 28 December 2026.
- **A page left open over an upgrade shows the answer its task was working on (WEB-U-744, WEB-E2E-236).** "This panel could not
  be displayed" stood where the conversation had been, until the page was reloaded. The page now has what it needs before the
  answer comes, and any other panel offers **Reload the page** at once, no longer only after **Try again**. It counts from
  the next upgrade on: reload the pages still open from an older version once. Found on 28 December 2026.
- **The guide no longer promises a command's output while the command runs (WEB-E2E-104).** It said that the open line shows
  the latest output as it comes; the server has always sent it once the command has ended. Found on 28 December 2026.
- **A watcher's report is no longer lost while the workspace is full (GW-I-691, WEB-U-857).** With Docker, a workspace over its
  storage limit starts no run for a watcher, and what the watcher had printed was dropped without a word on the page. Now the
  report waits above the message box, says that the workspace is full and what helps, can be cancelled, and goes to the agent
  once there is room. Found on 27 December 2026.
- **Copying large workspaces no longer gets the server killed for its memory (GW-U-332, GW-U-333, SBX-U-032, GW-I-667 to
  GW-I-669, WEB-U-834).** On a disk slower than the copy, what wasn't written yet filled the memory the server is allowed,
  and the system could end it. It now writes as it goes. Copies are made one at a time for each person, at most four
  at once on the whole server. A helper is no longer given up because its copy takes longer than ten minutes, and when its copy
  can't be made, its lead is told why: the server restarted, or the files are too large. A copy whose end couldn't be stored
  no longer counts as being made until the next restart, and what a copy left no longer keeps the server from starting
  (GW-I-696, GW-I-697). Found on 27 and 28 December 2026.
- **Settings › Sandboxes reads right on a phone, whatever the owner's address (WEB-E2E-343).** Beside an address of about 18 to
  30 letters, "Stops in about 9 min" could stand one letter to a line, with the state over the ⋯ button. Now the state goes to
  the next line when there is no room for it. Found on 28 December 2026.
- **An open preview goes on after a restart of the server or 15 unused minutes (WEB-U-860, WEB-E2E-326).** A link pressed in it
  then showed the server's error as text, and **Reload** opened the same forgotten address again. Now the preview takes a new
  address by itself and shows the page you chose. Found on 28 December 2026.
- **A helper's own page says that it failed (WEB-U-859).** While its team was still running, the place beside the title stayed
  empty once the helper's run had ended, also when it had failed; only the conversation below told why. Found on
  28 December 2026.
- **Settings › Limits names the limit that stands in the way (WEB-U-858).** Setting **Tasks running at once** below **Desktop
  environments at once** was refused with a sentence about running tasks per person, even when that limit was low enough.
  Now it names the Desktop limit. Found on 28 December 2026.
- **The guides say what a microVM's workspace takes on the server's disk.** Its file grows up to the workspace's whole limit and
  doesn't get smaller when files are removed or rewritten; deleting the workspace gives the space back. The microVM guide
  spoke of a few tens of MiB. Found on 28 December 2026.
- **`deploy/upgrade.sh` says how to upgrade an installation with skills (INST-U-032).** It doesn't upgrade an installation
  that uses the skills overlay, and pointed to a part of the guide about something else. Now it names the steps to follow by
  hand, and the guide's Skills section says what to add to them. Found on 28 December 2026.
- **The guide says how to bring a whole installation back after a lost disk.** Until now it described only the backup before
  an upgrade, which holds neither the workspaces' files nor the key that opens the saved keys. The deployment guide now has a
  backup of everything and its restore, each step tried with tasks in Docker and in microVMs. Found on 27 December 2026.
- **A task that can't reach a server of your own network is told what helps (GW-U-081).** The refusal said that only an exact
  address could be allowed. An administrator can also allow the server by its name, as an internal server, and the refusal now
  says so. Found on 28 December 2026.

- **A message you send while a long task still loads stays where you see it (WEB-U-830, WEB-U-831).** Sent in the first moments
  after opening a long task, it could disappear from the page for a while. It was not lost: it came back by itself, or was
  shown as not sent, with **Send again**. Now it stays on the page all the time, and one that was refused has **Retry
  message** beside it as well as its words in the box. Found on 27 December 2026.

- **A sent message stands on the page once, also in three rare moments (WEB-U-835).** For as long as one request took, it
  could stand there twice when the page had not read the waiting messages yet, or be missing when you sent another one from
  a second tab at the same time, or when you pressed **Cancel** in a second tab just after its environment had taken it.

- **An agent is told that a connector's call that was cut off may have been done (GW-I-686, RT-I-127, RT-I-128, CORE-U-115, WEB-U-851).**
  When a connector, a tool server or the computer got a call and its answer never came (the line broke, the time ran
  out, the task was stopped, its environment ended, the server was restarted for an upgrade), the agent read that the
  call had failed or "may be retried", though the other side may have done it. An agent that asks again then books or
  files a thing twice. Now it is told that the call may have been done, and to look first; so it is for a channel post
  and for a helper it started. For a message it can't look up (to another task, between a lead and its helpers, a
  question to you) it is told that the message may have been sent, and to say so if it sends it again; for a command,
  that it may have run in part. A call that never went out still says so. The page says "reached, but its answer was
  lost" instead of "could not be reached". The new code is `connector_answer_lost`, and `connector_timeout` no longer
  counts as retryable. A task gets this with its next environment. Found on 27 December 2026 by reading; no such case
  was reported.
- **A change in the settings no longer breaks a connector or a decision engine behind your own certificate authority
  (GW-I-699).** `ca_file` and `insecure_http` can only be set in `gateway.toml`, and the page says that they stay as they
  are. Every save of such a connector or engine in the browser lost them, even turning it off and on, and its server
  could not be reached from then on, after a restart either. Now a save keeps them. One that lost them gets them back at
  the first start of this version, and what you changed in the browser stays. Found on 28 December 2026 by testing.

- **An agent hears of a watcher that was lost in the run that started it (RT-I-129, CORE-U-116, GW-I-695, SBX-F-043).** A watcher
  runs until it is stopped. When its environment was lost while the agent was still at work in the very run that had started
  it, the watcher was gone, nobody told the agent, and the task waited for something that could no longer come. Now the
  agent is told, as it already was for a watcher from an earlier run, and can start it again. The task's header also says
  **Watching** as soon as that step is done, no longer only at the run's end. This needs the new sandbox images. Known limits: an
  environment lost during the very step that starts a watcher still takes it along unsaid. And what a watcher reports while
  the agent works waits in the environment until the run ends: if the environment is lost in that run, the agent is told of
  the watcher, but not of those reports. The guide said that the waiting list shows them during the run; it doesn't, and
  the guide now says so.

- **A report that waited is no longer lost when a run fails or is stopped (GW-I-676 to GW-I-682, GW-I-687, GW-I-693).**
  A watcher's report, another task's message or a channel's post that waited behind a run was dropped together with the
  person's own waiting messages when that run failed, was stopped, or its environment ended. They stay now, and go as
  the next turn; what you write after **Stop** goes first. A task that asked another one is told once when no answer can
  come, and why. Found on 27 December 2026 by reading and seen on a real installation.

- **A workspace in a microVM is never full for good (GW-I-689, GW-I-692, GW-I-064, SBX-F-048).** The server counts how
  much of a microVM's disk was ever used, and removing files doesn't lower that. A workspace that was over its limit
  once was taken for full from then on: no watcher's report, no other task, channel or team could wake its task, and it
  couldn't be copied, although there was room again. Such a task is woken now, and its workspace can be copied. What a
  task may write is still held to its disk's size.

- **An environment that the system ended says so (GW-I-690, WEB-U-846).** When a computer ran out of memory and ended an
  environment without the container engine's word for it, the page gave no reason. It now says what most likely
  happened, and that a message tries again.

- **An agent whose file is too large to hand on is told how large one may be (GW-U-139, GW-I-110).** A helper that reported a
  file over the limit, or a task that sent one to another task, read only that it was too large and had to guess. Now it reads
  the server's own limit too, 25 MB unless the administrator changed it. Found on 28 December 2026.

- **Settings › Status names only what is broken (GW-U-341, WEB-U-843, WEB-E2E-310 to WEB-E2E-313).** With Docker out of
  reach it listed three problems where there was one, and said that nothing was left behind without knowing it. With the
  database away it went on saying that new tasks can start. What couldn't be checked is now said as such.

- **Cancel stands only where it can work (GW-I-694, WEB-U-167).** While a message's environment was starting, the page
  offered **Cancel** on it, and the server refused every press.

- **Clearer words and links (WEB-U-838, WEB-U-844, WEB-U-845, WEB-U-847, WEB-U-163, WEB-E2E-302, WEB-E2E-314).** A model
  that took over is named as in the model picker. Two refusals say what is true: a Desktop where only microVMs run, and
  a task that belongs to somebody else. The task and the Keys page use one word, key. Links that a person has to press
  to go on are underlined. The **Context** tab of a task in a microVM says that it gets no skills yet, and Settings ›
  Environments no longer sends anyone to a script for a missing VM disk image, which the server builds itself.

- **A command that uses up its environment's processes is cleaned up (RT-I-126, SEC-010).** At the process limit no new
  thread could be started, so the clean-up after such a command gave up. It has a thread of its own now.

- **The agent's browser opens a site you have a key for (RT-I-130, SBX-C-029).** While a task held a key from Settings › Keys
  for a site, its own browser, on the Desktop too, answered that the connection wasn't private, and `wget` refused the site
  as well. curl, Git, Python, Node and Go were not affected, nor was the browser while no run was going on. It takes a new
  environment: a task gets it with its next one.

- **A long paste stays in its box, and a long title finds its task (WEB-U-848 to WEB-U-850).** A text of more than 64 KiB in
  the message box, too long to send as one message, was gone after a reload without a word. It stays now, up to a million
  characters. Searching for a task by its whole title failed when the title had more than 100 characters. And the guide now
  says what **Show more** does: it shows eight more.
- **What a run changed is shown also when it wrote thousands of small files (GW-U-329, WEB-E2E-281).** In a task on a microVM, the
  changes of a run that wrote many small files, from a few dozen on, could often not be read. The answer then said "No files
  changed", which was wrong, and the page asked again every 10 seconds, once for each answer, for as long as it was
  open. The files themselves were never affected. The server now takes such an answer however fast it arrives, within the
  same bounds as before. It also stores its copies of the files many at a time (GW-U-330): one after another, thousands
  of them could take longer than the 10 seconds a request may, on Docker too.

- **The page no longer says "No files changed" when it doesn't know (WEB-U-824, WEB-U-825).** When the changes can't be read,
  the line under the answer says "What changed couldn't be read", with **Try again**. When they were never recorded, it says
  nothing of files. The page asks again by itself, once for the whole task and more and more rarely, up to 4 minutes
  apart. It asks at once when a new run ends.

- **A message you sent stays on the page while its environment starts (GW-I-652, WEB-U-820, WEB-E2E-278).** When an
  environment ended just as it was loading a task, the message it had been given left the waiting list before any run had
  begun. The page could say "Done" for up to a minute without the message. It now stays on the page, under "Starting…",
  until its run begins, in every tab and for everyone who sees the task.

- **A reply that has to be asked for again no longer ends a run after two lost connections (CORE-E-054).** A step has three attempts. When two connections were
  lost and the third reply had to be asked for again, because its tool call couldn't be read, the run ended with an
  internal error. Asking again no longer uses up an attempt, so the task goes on.

- **A page no longer fails to load now and then after a short pause (GW-I-651).** The server could send a request over a
  connection that the web part was just closing, about six seconds after the last one, and answered "502". It now asks
  once more, on a new connection.

- **An agent's search goes through one person's notes of past tasks at a time (TOOL-U-185).** In a workspace that several
  people share, one search could go through everybody's notes in `.tqa/memory/tasks/` at once. Such a search is now
  refused, and the answer names the folder to search instead. A search of the whole workspace leaves `.tqa/` out. It is no
  lock: people who share a workspace share its files.

- **An environment no longer starts for nothing when an agent leaves a channel (GW-I-649).** When an agent was removed from
  a channel, made a reader, or its channel ended, just as a post was about to wake it, its environment could still start
  and then do nothing. The agent never got the message. Now the wake is taken back while it waits for a place.

- **A long line of waiting tasks slows the server down less (GW-I-650).** Every second, and whenever a place comes free, the
  server looks through the tasks that wait. It asked the database twice for each of them; now it asks once for all.

## 18.6.4 (27 December 2026)

A small fix release, for everyone on 18.6.3. A long task whose first message is long could stop answering for
good; it goes on now, with nothing lost. The agent also finds a file by its name alone. No database migration, no new
setting and no protocol change (revision 18, as in 18.6.3). A task gets what is new with its next environment; the
[upgrade notes](deploy/README.md) say what to do with a stuck one.

### Fixed

- **A long task with a long first message no longer gets stuck (CTX-U-037, CTX-U-038, CORE-E-052, CORE-E-053).** In 18.6.3,
  a new summary of such a task could end exactly where the last one had ended. The task's environment then ended, and
  again at each new start, so the task never answered. It could happen when the first message was longer than 8 KiB
  (about 8,000 letters) and the last few steps were large, also in a task that an earlier version had summarised. A
  summary now always takes in something new, and a task that is stuck like this goes on once it has a new environment.
  Found on 27 December 2026.

- **The agent finds a file by its name alone (TOOL-U-183).** When it searched a folder for a name such as `alpha.rs`, only a
  file at the top of the workspace counted, and the search came back empty as if the file weren't there. Now a name without
  a folder is found at any depth. Hidden and ignored files stay out as before.

- **A search that begins "at 0" begins at the start (TOOL-U-184).** Some smaller models ask for the first page of results
  that way. The search was refused, and the agent had to try again.

## 18.6.3 (27 December 2026)

A fix release. A long task lasts longer, needs less memory and no longer gets stuck on a text that is too long for its
model. When a model or an environment fails, the page says why and what helps. Signing out, or taking someone's access
away, now ends what is open everywhere, and an agent in a channel can do no more than its person. No database migration;
revision 18 as in 18.6.2, with a few new optional fields; and one new setting, which you need only behind an HTTPS proxy
(`[server] trusted_proxies`). In the API, some refusals answer with another code. A task gets what is new in its
environment with its next one; the [upgrade notes](deploy/README.md) say how a task that watches gets one, which codes
changed, and what to look at once.

### Changed

- **In a channel, Enter now sends your message, as in a task (WEB-U-787).** Shift+Enter makes a new line, and the
  channel's empty box says both, except on a phone and in a window as narrow as one. In **Propose** and **To-do**,
  whose first line is the title, Enter still makes a new line, and Ctrl+Enter sends.

- **A waiting wake says what is in it (WEB-U-805, WEB-U-806, WEB-U-807, WEB-E2E-275).** While the agent works, a
  watcher's report that waits under the message box shows its first words, so you can see what **Cancel** would drop.
  Several reports of one watcher that go to the agent together are one line that says how many it holds. Another task's
  message shows its first words too. What came from outside is shown as plain text, never as a link. While you have
  taken over the desktop, the line says that it goes when you hand it back.

### Fixed

- **The agent finds again what was said earlier in a long task (TOOL-U-182).** After a summary, the earlier messages
  stand in the task's history file, and the agent is told to search it. That search always came back empty, so the
  agent could say that something was never mentioned although it was. Now it finds the text, and long results that
  were put aside as well.

- **The agent's keys reach a new Desktop's browser (SBX-U-031, RT-I-121).** Now and then, the browser's window was there
  before the desktop was ready to give it the focus. What the agent typed then went to no window until something clicked
  on the browser. Now the browser starts only once the desktop is ready, and its window gets the focus when
  no window has it.

- **A message that is too long for the model no longer leaves its task stuck (CORE-E-049, CORE-U-109, LLM-U-066).** A
  pasted list of numbers can have three times the tokens that ordinary text of its size has. When the model's server
  refused one, every later message brought the list along and was refused as well. Now the next message is answered;
  the list stands whole in a file in the task's workspace, where the agent looks it up. The page says what helps:
  attach a long text as a file, send it in parts, or choose a model with a larger context window. When a command's
  result is too long, the agent makes room and goes on by itself.

- **A long first message no longer takes the room of the whole task (CORE-E-047, CORE-E-048).** A task's first message went to
  the model whole with every step. From the first summary after its own run on, one of more than 8 KiB goes with its
  beginning, its end and the place where the rest is. The page shows it as you sent it.

- **Summaries of a long task fit a small model (CORE-E-050).** On a model with a small output limit, a summary was
  often cut off and lost, and a plain list of what had happened took its place and grew. The model is now told how
  long its summary may be, and asked once more for a shorter one.

- **A long task needs far less of its environment's memory (RT-I-116 to RT-I-118, CORE-U-110, CORE-U-112).** The
  agent's runtime held a task's whole history three times, and for moments a fourth. With the default 0.5 GB of
  memory, a task that watched something day and night ran out of it within about a week and couldn't go on. The
  history is now there once, without the text a command printed, which its result has again, and without the model's
  reasoning data from before the last summary, which nobody reads any more. In our measurement such a task took a
  third of the memory it took before. The task's page still shows everything.

- **A task that stays connected for days goes on working (RT-I-108 to RT-I-111, CTX-E-012).** The environment keeps each
  event until the server has it, but it forgot them only when it connected again. On a connection that stood for about a
  week, a busy task's store was full: its environment was replaced in the middle of a run, or a watcher's lines were
  dropped and the task stayed silent. Now it forgets what the server has while the connection stands. A watcher's line
  that finds no room waits and is sent later. A run that writes faster than the server stores waits for it too, instead
  of ending with its environment (RT-I-114, RT-I-115).

- **A watcher wakes a very long task sooner (CORE-U-114).** Each message and each wake lists the steps of the whole
  task, and the time for that grew with the square of the task's length. In our measurement, a wake with three tool
  calls after 70,000 events took the agent's runtime over 7 seconds, not counting the model; now it takes about 1
  second. In a short task you will notice no difference.

- **A repeated or long output of an earlier message is the right one (CORE-U-111, CTX-U-034).** On a route without
  native tool calls, and where a decision engine makes the calls, every message's work numbered its calls anew. So a
  later long output took the place of an earlier one's file, and the line that stands for a repeated output could point
  the model at another call. Each call now has a name of its own, and each file too, also where the model's server uses
  a call's name again. Tasks you have stay readable; a file that was already replaced doesn't come back.

- **Notes an agent takes in a long task no longer make its next request expensive (CTX-U-033).** Once a task had been
  summarised, each note the agent wrote for itself went to the model twice and changed an early part of the request, so
  a provider's cache served almost nothing of it. The notes now stand once, and what comes before them stays the same.

- **A new run after a Desktop run is no longer summarised early (CORE-U-108).** The runtime kept room for the earlier
  run's last three screenshots, which are gone by then and never sent. In a small context window that could bring a
  summary up to 4,800 tokens too soon.

- **An agent sees its own pictures on a route without native tool calls (CORE-U-107).** With "Native tool calls" off, a
  model that reads pictures never got the screenshots the agent took, the pictures it read or the pages of a PDF: only
  the words of each result reached it. They now go with their results, as on any other route, and so do the sounds a
  hearing model's agent reads.

- **A task whose environment keeps stopping says why (GW-I-642, GW-I-643, GW-I-648, WEB-U-817).** The page only said
  that the environment couldn't be started and to send the message again, which could only fail again. When the
  environment ran out of memory, it now says so, and suggests a new task in the same workspace or more memory. When a
  task has grown too long to go on, it says that and suggests a new task in the same workspace. The page no longer
  says that an environment won't restart while it is restarting (WEB-U-818). If the environment of a run that is still
  open ends again at its start, the next start uses the environment's current image, so an update can cure the task
  (GW-I-644).

- **A task learns that its watchers ended with their sandbox, however the sandbox ended (GW-I-641).** When a task's
  sandbox stopped because of an error of its own, the agent went on in a new one and was not told that its watchers were
  gone. Now it is told, as after any other loss, and can start them again.

- **Signing out ends what is open elsewhere (GW-I-460, GW-I-624, GW-U-322).** A task or a channel that was open in
  another tab, a desktop's screen and a web preview's link went on showing what came next after you had signed out,
  changed your password or lost your access, until that page asked the server for something else. They now end within
  seconds. The same goes for a revoked API token and for an account that an administrator switches off. Your other
  browser stays signed in where it keeps its session, and a download under way finishes.

- **In a channel, an agent can do no more than its person (GW-I-475, WEB-U-778).** Somebody who only reads a channel
  could add an agent that posts, votes and takes to-dos, and a person made read-only kept agents that did. Such an
  agent now joins as **Reads only**, and making a person read-only takes their agents along; the page names them and
  asks first. The channel's owner can still let such an agent speak. Agents added before keep their role: after the
  upgrade, look through **Members** of your channels once.

- **Behind an HTTPS proxy, one person's wrong passwords no longer keep everyone out (GW-I-472, GW-U-263).** Ten
  sign-ins and thirty failed API tokens a minute are allowed for each address, and through a proxy everyone had the
  proxy's. Name your proxy in `[server] trusted_proxies`, and each person has their own limit; the [administrator's
  guide](docs/admin-guide/README.md#https-for-peoples-browsers) shows how. Until you do, only one thing is new: the
  server's log names an address that forwards requests for others.

- **A tool server or connector that you add to a task, or take from it, counts from your next message (GW-I-483,
  RT-I-086).** While the task's environment ran, the agent went on with the old ones. It now has the new ones before
  your message reaches it. Its files, its desktop and its watchers stay, and an upload under way is finished first.

- **A helper that is brought back can do no more than its lead (GW-I-482).** When a lead had lost a tool or a tool
  server since the helper last worked, a helper brought back with its files could still use it, as long as its
  environment ran. A helper that loses a tool now goes on in a new environment, with its files; if it had a watcher,
  it is told that it ended.

- **An agent profile's list of tools also holds for messages between your tasks (GW-I-481, GW-I-625).** A profile that
  leaves out the tools for listing your tasks and writing to them took them from the agent, but a command in its
  environment could still ask the server for the same. The server now refuses it. Only your own tasks were ever within
  reach.

- **A task that the model ended says why (WEB-U-780).** When the model's server was overloaded, limited your requests,
  or broke off its answer, the page said that the provider had refused the request. It now names what happened and what
  helps: wait a few minutes, send the message again, or choose another model. A refused key and a wrong setting are
  named too, and an administrator reads where to check them. The server's own words still come first. They were
  lost when the server limited your requests; now they come then too (LLM-U-062, CORE-U-104). A task with too
  many tools is no longer told to start a new task because the conversation is too long.

- **A message that wasn't sent stands on the page once (WEB-U-781).** Its text was in the message box and above it. On
  New task, the reason now comes in your language; it was always in English.

- **Stop works however many messages wait (GW-I-631, WEB-U-796).** With 64 messages waiting in a task, **Stop** and
  **Stop and send now** were refused and the agent went on. The limit now counts messages only. If a Stop doesn't go
  through, the page says so, also when a message was refused before it. While the agent works, the task's header keeps
  saying "Working…" when a message isn't sent; the message itself says why (WEB-U-638).

- **Waiting says for what (GW-I-627 to GW-I-629, WEB-U-794, WEB-U-795).** At your own limit of running tasks, the page
  said that you were waiting for a free slot, even with places free. It now says that one of your own tasks must finish.
  When too many of your messages wait in a task, it says so, and that you can remove one; it blamed another run. When the
  copy of a task's files failed, it no longer asks you to wait. In the API: `429 messages_waiting` (it was `busy`), `409
  workspace_copy_failed` (it was `workspace_not_ready`), and the queue reason `own_limit`.

- **A deleted model no longer takes a task with it (GW-I-612 to GW-I-617, WEB-U-783, WEB-U-784).** When an administrator
  deleted a model, a task on it lost its sandbox and its watchers at the next restart of the server, and nobody was
  told. Both now stay. A message to such a task is refused at once with the reason, and goes once you choose another
  model. A task whose agent profile set the deleted model was stuck for good; you can now choose another model for it.
  Before a model is deleted, the page says which tasks, agent profiles and helpers use it. In the API, a model that
  doesn't exist answers `409 model_gone`; it was `403 forbidden`.

- **A message that another task can't take leaves no files there (GW-I-632).** When an agent sent another task a message
  with files, the files were copied first. If the message was then refused, they stayed in that task's uploads, once more
  with each try.

- **An answer that a router broke off is no longer taken as complete (LLM-U-063).** When a model's provider fails in the
  middle of an answer, some routers send the error together with the last piece of the answer. Only the piece was read.
  Now the call is tried again, or the task says why it stopped, in the server's own words.

- **A new task whose first message is refused doesn't stay in the list, empty (WEB-U-802).** Each try with another model
  left one more. Files that you had attached now go to the next task too; its message named them, but they weren't there.

- **An administrator always gets the way to a model whose settings aren't valid (WEB-U-803).** The link was missing when a
  message was refused as it was sent again, and it said the model's internal name.

- **A message that is too long says so, before it is sent (WEB-U-815, WEB-U-816, GW-I-640).** One message holds 64 KiB:
  about 65,000 plain letters, or about 21,800 Chinese characters. A longer one was refused with "The agent and this page
  couldn't understand each other", and Retry could only fail again. The box now says that the message is too long, and
  what helps: shorten it, or attach the text as a file. In the API such a message answers `413 body_too_large`; it was
  `400 invalid_frame`.

- **Editing a waiting message no longer loses it (WEB-U-815).** When the edited text was too long, the waiting message
  was removed first and the edit was then refused, so the agent got neither. The message now waits until its edit can
  be sent.

- **A long text you paste is no longer cut off without a word (WEB-U-815).** The message box kept the first 60,000
  characters and dropped the rest. It now keeps the whole text and says when it is too long to send.

- **An agent whose model fails no longer tries again without end (GW-U-321, GW-I-618 to GW-I-623, WEB-U-785).** In an
  agent team the lead or a helper started again every 15 seconds while a message waited for it, and in a channel an
  agent every 5 seconds, with a line in the channel each time. It happened with a refused key, for example. Now it tries
  at once, then after 1, 5 and every 15 minutes. A new message, another model or a repaired one starts it at once. A
  channel gets one line for a row of failures, which says what helps, and a lead is told once.

- **A lead that watches knows why its helper waits (RT-I-105, TOOL-U-176).** While a task watches something it
  keeps its files, so a helper that works on the lead's own files couldn't start, and the lead was only told to end its
  turn. It now reads so as it starts the helper, with what helps: give the helper a copy, or stop the watcher once its
  work is done. This needs the new environments.

- **A spreadsheet's preview says why a total is empty (GW-U-323, GW-U-324, WEB-U-786).** The agent's tools write a new
  spreadsheet's formulas without their results, which a spreadsheet program works out when it opens the file. The Files
  panel shows saved results only, so the totals of a new file looked forgotten. A line above the table now says it, and
  another one says when the file has charts, which the preview doesn't show. **Download** the file to see both.

- **A link that opens on this computer only says so (WEB-U-788).** On a new installation at `http://localhost:8080`, an
  invitation or a reset link can't be opened on another computer. The box with the link now says it, with a link to the
  part of the admin guide on setting up an HTTPS address.

- **Getting back into your account (WEB-U-789, WEB-U-790, GW-I-626).** On the sign-in page, what you type now replaces the
  password the browser filled in, where the two used to mix. After a reset link, the page shows whose password it set, and
  an empty **Password** box is ready to type in. The sign-in page says where the only administrator finds help, and
  `deploy/install.sh --reset-password` with an unknown or disabled address names the administrators who can sign in, and
  the line to run.

- **A thinking level's own word stands beside its name (WEB-U-791).** An administrator who allows `max` found "Maximum" in
  the Thinking menu and wondered. The menu and the model's page now show both where they are different words. The model's page also says that
  **Request field** has no effect on Responses and Messages.

- **A saved model takes a key where you look for it (WEB-U-792, WEB-U-793).** The way to give a key to a route that was
  saved without one was hidden under Advanced, and Check said that the server had refused the route's key. The form now
  asks whether the route needs a key and takes it there, and Check says that the route has none, with a button that leads
  to the box. Save with a key typed and not stored offers to store it, where it asked for a secret before.

- **Small things in Settings (WEB-U-797 to WEB-U-799).** After you change a route's address, model, protocol or key, the
  list offers its check. A limit's range reads "From 1 s to 24 h." instead of "From 0.02 to 1440." minutes. A route
  without a display name shows in that box the name people see.

- **On a phone, a task's watchers take one line (WEB-U-800).** The header says "Watching: 1" with **Stop watchers** beside
  it, where a piece of the command pushed the button to a second line. A tap on the words shows the command.

- **Limits stays a table when you change one (WEB-U-801).** Two words under one value ("Set here") could turn the whole
  table into cards, in French on a usual laptop. In most languages those words also read as an order; they now say that
  the value was set there. "Added here" is put right the same way in Japanese, Thai and Chinese.

- **Your sign-in no longer runs out while you have control of a desktop (GW-I-607, GW-I-608, WEB-U-779, WEB-E2E-267).** A
  sign-in lasts 24 hours unless your administrator set something else. When it ended during a Take over, the page went to
  sign-in, the desktop was handed back in the same moment, and a message that waited for the hand-back went to the agent.
  Now the sign-in lasts for as long as you have control, and at least about an hour after you hand back, unless the
  administrator's own `session_ttl` is shorter. Signing out in another tab, a new password or an administrator switching you off
  still ends a Take over, now within ten seconds, and the panel says why, with the way to sign in; the text you were
  writing is kept.

- **A full workspace is no dead end (GW-I-473).** Once a task's files passed the workspace's limit, every new message
  was refused, and the page told you to delete files, which it has no way to do. Now your message goes through, so you
  can ask the agent to make room. Its run may add a little, 64 MiB, and is stopped past that. Watchers, channels and
  other tasks don't start a run there while the workspace is full.

- **Settings › Sandboxes counts every task that waits (GW-I-479).** A task whose run was cut off by a restart, or by its
  sandbox's time limit, and that waits for a free place to go on, wasn't among the tasks "waiting for a sandbox". Only
  tasks with a message waiting were counted.

- **Waiting for a free network costs nothing (GW-I-480).** When no network was left for a new Docker sandbox, the
  server tried again at once, over and over, for as long as it lasted, and filled its log. Now one waiting task tries
  about once a second, and all go on as soon as a network is free. Tasks in microVMs don't wait for it.

- **Some translated messages said something else than the English.** In Thai, "no longer exists" had lost its verb in
  13 messages. In seven languages, the first page of a new installation sent you to the wrong place for the setup
  token. In Chinese, the start page asked what the proxy should do, not the agent. Single messages in Spanish, French,
  Japanese, Korean, Malay, Tamil and Vietnamese are corrected too, most of them about something that failed or waits.

### Known issues

- **A task that goes on for weeks can still run out of memory.** Its environment holds the task's whole history,
  though less of it than before. From our measurements we expect a task that watches something day and night to fill
  the default 0.5 GB after about 16 to 25 days. More memory for its environment helps at once: with 1 GB it lasts
  about twice as long ([Settings › Environments](docs/admin-guide/settings-environments.md)). A new task in the same
  workspace starts afresh.

## 18.6.2 (26 December 2026)

A fix release for long tasks. The agent no longer forgets a message of yours when a long task is summarised more than once, and
a task that lost one gets it back. A very long message is never answered twice. A model server's answer goes on without the
key it was asked with. No database migration, no protocol change (revision 18, as in 18.6.1). A task gets what is new for its
memory with its next environment; the [upgrade notes](deploy/README.md) say how a task that watches gets one.

### Changed

- **Answers go on without the key they were asked with (GW-U-317, GW-U-318, GW-I-609, GW-I-610).** The gateway takes
  the key it sent with a request out of the answer of a model server, a connector or a decision engine. Use keys of at
  least 16 characters where you choose them yourself; the administrator's guide says why. A model server that
  compresses its answers unasked, which no task can read, is refused with words that say so. Answers stored before the
  upgrade stay as they are: if one of them shows a key, change that key.

### Fixed

- **A long task no longer forgets one of your messages (CTX-U-031, CORE-E-044).** When a task grows long, its earlier part
  is summarised, and the message the agent is working on is kept whole beside the summary. If a later message led to a
  second summary, that earlier message was lost: the agent had it neither in its conversation nor in the summary, nor in
  the file where it looks up what was summarised. It is now taken into the next summary and into that file. A task's
  first message was never lost. A task that lost a message this way finds it again in that file from its next run on
  (CORE-E-045). Found on 25 December 2026.
- **A full disk no longer costs a long task its past (CORE-E-046, CTX-U-032).** What a summary replaces goes into a file in
  the task's workspace, where the agent looks up earlier messages. When that file could not be written, on a full disk or
  in a closed folder, those messages were in neither the conversation nor the file, and they stayed lost when there was
  room again. The file is now made from the task's own record, which holds everything: as soon as it can be written, before
  the next summary or the next run, it is complete again. Found on 26 December 2026.
- **A very long summary no longer stops a task (CORE-E-043).** When a model wrote a summary that just fitted the size allowed,
  the name of that file made it too large. The task then stopped without a word, and writing to it helped only if the model's
  next summary was shorter. The summary's oldest items now make room. If a task still stands like this after the upgrade, press
  Stop and write to it again; nothing in it is lost. Found on 26 December 2026.
- **A very long message is never answered twice (GW-I-633).** When a task's sandbox was lost just after it had taken a
  message of about 64 KiB, and before its run had started, the message was sent again although the next sandbox answered
  it anyway, so its work could be done twice. Such a message is now recognised whatever its size.

## 18.6.1 (26 December 2026)

A fix release with one new ability: a model that hears listens to your voice messages itself, and Check route proves
that a model sees and hears. A watcher runs until it is stopped. A damaged picture or sound no longer ends a task. A task
whose sandbox lost its network answers again by itself, Stop works also when the connection to the sandbox had just
ended, and a message never waits hours for a sandbox that can't be reached. After a restart or an upgrade of the server,
open pages come back by themselves or offer their reload. No database migration. The runtime protocol is revision 18 (17
in 18.6.0), and earlier runtimes go on working.

### Added

- **A model that hears gets your voice files (PROTO-U-054, LLM-C-033, CORE-U-101, TOOL-U-174, GW-I-603, GW-U-314,
  RT-I-104, WEB-U-768, WEB-U-770 to WEB-U-772, WEB-E2E-252).** Attach a voice message or another sound file, or let the
  agent read one from its workspace, and a model that hears listens to it itself: WAV, MP3, M4A and OGG, as messaging
  apps save voice messages, up to 20 minutes and 10 MiB each. A recording whose file doesn't say how long it is goes to
  the model's server, which then decides. No transcription service is involved, and the sound goes only to the task's
  own model. An administrator switches on "This model can hear" in Settings > Models and then runs Check route. On a
  server that speaks Chat Completions, WAV and MP3 are taken; for another format the agent is told to convert the file
  first. A model that can't hear says so and what you can do, where the agent used to see only "binary file". The page
  says it too, before you send the message. Opened in Files, a sound file says that it is one and to download it. An
  environment built before this version hears nothing until it is updated.

- **Check route now proves that a model sees and hears (GW-U-314, WEB-U-769).** Some servers accept pictures or sound and
  leave them out without a word. For a model that is set to see, the check now sends a small picture and asks for its
  colours; for one that is set to hear, a few beeps to count. Only a right answer passes. A model whose check fails for
  its pictures still works for tasks in text.

### Changed

- **The guide says how the only administrator gets back in.** [Settings: people](docs/admin-guide/settings-people.md#get-back-in-as-the-administrator)
  has a section of its own now: check the address, list the administrators' addresses, make the link, step by step.

### Fixed

- **On a phone, a conversation no longer slides sideways (WEB-E2E-269).** A long file name in the line under an answer
  ("Created …"), or a long address or name in a notice or above a message, stood out of its line and made the whole
  conversation wider than the screen. A finger could then push every line aside, and it stayed there. These lines now
  break where the screen ends, and the conversation moves only up and down. Wide code and tables still scroll in their
  own box.

- **A watcher runs until it is stopped (GW-I-605, GW-U-315).** A task that watched something, such as a messenger, stood
  still after eight hours at the latest: the longest life of an environment ended its sandbox, and whatever the watcher
  held only in memory, such as a sign-in, was gone. Now neither that limit nor idle time ends a sandbox while one of its
  watchers runs, also after a restart of the server. **Stop watchers**, the agent and an administrator end it, as
  before. After a crash or a restart of the computer the agent is woken to start it again. A watching task keeps its
  place among the tasks running at once, and its workspace: another task on the same workspace waits until the watcher
  has ended, where it used to end it without a word (GW-I-606). The waiting task says which of your tasks watches, or
  that another person's does (WEB-U-776). No page names an hour any more at which a watching task ends (WEB-U-775):
  **Settings > Sandboxes** says "Runs while it watches"; point at these words, tap them or reach them with the Tab key,
  and they say the whole sentence (WEB-U-777). **Settings > Limits** says "Not while watching" at **Longest environment
  life**, and the whole rule stands in that limit's **Edit** window.

- **Pictures reach a model on vLLM through Responses (LLM-C-003, LLM-U-052).** vLLM refused every request with a picture there
  ("Field required"), as the picture didn't say in what detail to read it. Now it says `auto`, which is the default anyway.
  Chat and Messages on the same server were not affected.

- **A damaged picture no longer ends a task (CORE-U-102).** Some model servers answer with an error to a picture they can't
  decode. Such a picture went out again with every later message, so the task answered nothing any more. Now the request
  is repeated without it, the agent reads that the file may be damaged and can check or convert it, and the task goes on.
  The same holds for sound files.

- **A model server's reason for a refusal reaches you from more servers (LLM-U-061, WEB-U-773).** Some servers send the
  reason in another place of their streamed answer. The page then said only "Code: protocol". Now it shows the server's
  own words, for example that a picture couldn't be read.

- **A step that was asked again says the right reason (WEB-U-774).** After the model's server had refused a request, for
  example over a damaged picture, the step said that the model's reply couldn't be read. Now it says that the model server
  had an error. A reply that really can't be read says so, where it said only that a request failed.

- **The agent knows when a program was ended for memory (TOOL-U-175).** In a Docker environment with little memory, the
  system can end a program that uses too much of it, or that writes a very large file quickly. The agent read only
  "Killed" and had to guess. Now the command's result says that the environment ran out of its memory, how much it has, and
  what helps: such a file in smaller parts, or more memory in Settings > Environments. MicroVMs don't report it yet.

- **Going back to this version from a later one no longer stops the server (GW-I-604).** A model stored by a later version
  can have a setting this one doesn't know. The server then didn't start. Now it uses the model without that setting, and
  its log names the model and the setting. This helps from this version on: going back to 18.6.0 or older still needs the
  step in the upgrade notes.

- **An older picture is no longer mixed up with the latest one (CORE-U-103).** Some model servers give the tool calls of every step
  the same identifier. When the agent had read several pictures or PDFs there, an older result could show the file it had
  read last. Now each result keeps its own.

- **A model whose allowed reasoning levels name one twice works (GW-I-599, GW-U-312, WEB-U-758).** Such a model could be
  saved, and its check passed, but every task on it ended before its first message, with "runtime exited before
  registration: code 2". Now a level named twice counts once. A model saved like that before works after the upgrade
  without being saved again. Save and Check route now also refuse what no task could start on: more than 16 levels, a
  level longer than 64 bytes, and a model name longer than 256 bytes.

- **A model that no task can start with says so (GW-I-600 to GW-I-602, WEB-U-759, WEB-E2E-248).** If a model's settings can't
  work, the message you send isn't lost in a sandbox that ends: it is refused at once, and the page says that this
  model's settings aren't valid. You can choose another model or ask an administrator. An administrator reads which
  setting to check, with a link to the model. If only a fallback model is wrong, the task runs without it, and the
  server's log names it. When an agent stops while starting for another reason, the page no longer says to rebuild the
  environment, but to look for the reason in the server's log.

- **On a slow connection, a Desktop task shows the agent's answer at once (WEB-U-754, WEB-E2E-247).** Until the words for the
  desktop's own steps had loaded, the page left out the answer with them, and showed only when it was given. Now the
  answer and all other steps are there from the start, and each desktop step gets its words when they come.

- **A task whose sandbox lost its network for a while answers again by itself (RT-I-095 to RT-I-097, GW-I-576).** After a cut
  of about a minute or more, on Docker and in microVMs, an idle task's sandbox didn't notice that its connection had ended.
  A message you sent then had no answer until the server was restarted. Now the sandbox asks after a minute of silence
  whether the server is still there, and connects anew if it isn't answered. Your message goes out as soon as it is back.
  This was a known issue of 18.6.0. A sandbox that was already running before the upgrade doesn't have this yet: if it
  can't be reached, it is replaced after two minutes, once a message waits for it (below).

- **A sandbox that can't be reached no longer holds your message for hours (GW-I-588, GW-I-589).** When a sandbox ran but
  couldn't connect to the server at all, a message for it waited until the sandbox's longest running time was over, 8
  hours by default. Now it is replaced after two minutes, and the new one gets the message; the task's files are kept. A
  sandbox with a run still going is left alone, unless you had pressed Stop. A Desktop whose screen you hold stays until
  you hand it back.

- **Stop works also when the connection to the sandbox had just ended (GW-I-592, WEB-U-753, RT-I-099).** The page said that it
  was stopping, but the run went on, and pressing Stop again on the same page did nothing. Now the Stop goes out again as
  soon as the sandbox is connected, until the run has ended. If the sandbox is lost meanwhile, the run ends as stopped
  instead of going on in the next one.

- **What you write after pressing Stop is the next message (GW-I-130, GW-I-592).** A message sent in the moment between Stop and
  the run's end was taken for one that had been waiting, and was said not to be sent. Now only what waited before you
  pressed Stop is left out, as the page says; what comes after it goes to the agent as the next turn.

- **A Desktop's screen that froze comes back (SBX-U-030).** The program that sends the picture could hang without ending, and the
  screen then stood still for good. Now it is noticed within about 40 seconds and started again; what runs on the Desktop
  goes on. This needs the new Desktop environment image.

- **A Desktop's screen no longer runs out of places (GW-U-305, RT-I-098).** A view that ended in an unlucky moment, or whose
  network was cut while the picture moved, kept one of a task's four places. With all four gone the screen could not be
  opened again, at worst until the server was restarted.

- **What failed while the server restarted comes back by itself (WEB-U-743, WEB-E2E-239).** Behind a proxy, Channels and
  Settings > Models stayed on "could not be loaded" after the server was back, until you pressed **Try again**.

- **A page left open over an upgrade offers its reload (WEB-U-744, WEB-E2E-236).** A panel opened for the first time after
  the upgrade said "This panel could not be displayed.", and **Try again** could never help. After one more try it now
  offers **Reload the page**; a message you were writing stays.

- **The notice that the server can't be reached covers nothing any more (WEB-U-750, WEB-E2E-242).** It lay over the message
  box and your account's name. It is a band under the task's header now, or at the top of the page, with the one
  **Reload the page**; what you are reading stays where it is.

- **"Watching" goes when its sandbox was lost while the server was away (WEB-U-745, WEB-E2E-240).** The page went on saying
  it until a reload.

- **A message waiting on a held Desktop no longer says that it goes when the agent finishes (WEB-U-749, WEB-E2E-244).**
  For a moment after a task's page opened, longer on a slow line, the message box said so while somebody held the
  Desktop. It now says when the message goes only once it knows.

- **The clock before "Waiting to send" keeps its size and its place (WEB-E2E-245).** On a phone it shrank to about half its
  size, and when the line beside it took two lines it hung below the words.

- **An agent team says the right thing about its helpers (GW-I-590, GW-I-591, WEB-U-735).** A helper that joined in a later round
  was told that its earlier work stands. One that had never started was said to have stopped before it reported. And when
  a helper failed, its page often said only "failed." Now each is said as it was, with the reason.

- **The preview names only sites that were really refused (WEB-U-748, GW-U-310).** "Blocked by the network setting" also
  named addresses that a script only mentions, for an app that loads nothing from the internet. This line and
  those about files a page asks for in vain stand under the page now, so their coming moves nothing.

- **A slow database is called slow (GW-U-306, WEB-U-672).** When the database was running but took too long to answer, the page
  said that the server can't reach it. It now says that it takes too long, and to try again shortly.

- **A message caught by a lost sandbox reaches the next one at once (GW-I-574).** It used to wait up to a minute after the new
  sandbox had started.

- **A message that waits for a new sandbox starts one, not two (GW-I-593, GW-U-311).** In a rare moment on a busy server, a
  sandbox that had just made room for another task was asked to go a second time. The task's next sandbox was then ended
  as soon as it was made, and your message waited for one more start, and then went out.

- **A deleted task gives its place back (GW-I-577).** If the task's sandbox had lost its connection, it ran on after you deleted
  the task, and kept others waiting for a place until its longest running time was over.

- **Deleting what another tab has already deleted is no error (WEB-U-742, WEB-U-747, WEB-E2E-238, WEB-E2E-241).** The task or
  workspace simply goes from the list.

- **The model reads each tool's name before its description (LLM-U-060, GW-I-587).** We sent a tool's description first and its
  name after it. A model server that pastes this text into the prompt as it comes showed the model a description before
  the name it belongs to. Now the type, the name and the description go out in this order. After the upgrade, the first
  answer of a long task may take longer once, because the model's server reads the conversation anew.

- **The built-in demonstration claims no work it didn't do (TK-U-061, TK-U-062).** Without a model of your own, each message
  after the demonstration's end was answered as if a file had been changed again. The answer now says that the
  demonstration is over. A task named after the first words of a longer message ends in "…".

- **A long list of people leaves no empty window after it (WEB-E2E-235).**

- **A page your browser cut off from the server says so, and offers the reload where you need it (WEB-U-728, WEB-U-729,
  WEB-E2E-228).** When the server's self-made certificate was renewed, a task page left open went on showing what its
  watcher printed, while **Stop watchers** only said "The watchers weren't stopped. Try again."; the notice that offers a
  reload came late and stood at the page's far end. Now the page says within seconds that it can't reach the server any
  more, and **Reload the page** stands in the place of **Try again** and **Stop watchers** until the server answers. An
  error message is also read whole on a wide page, no longer cut to one line.

- **What you type before a page is ready stays (WEB-U-730, WEB-U-731, WEB-E2E-229).** On a slow connection, an email and a
  password typed or filled in early on the sign-in or setup page disappeared, and the button then asked for the email. The
  same happened to a message typed early on **New task**. Now the text stays and is sent. A message you had begun there
  before comes back too, with the new text below it.

- **The time a task has worked goes on when its page is loaded again (WEB-U-732, WEB-U-734).** With a slow model, a page
  loaded again in a quiet stretch counted from the reload ("Thinking… · 1 s" after minutes), until the next word came. It
  now counts from the start, also after a dropped line. When your computer's clock is set right while a task is open, the
  time follows after a few more words from the agent.

- **A limit's range is said once (WEB-U-733).** After a value outside it, Settings > Limits said the allowed range in the
  message and again in the line below. Now the message alone says it.

- **Take over no longer jumps away as you press it (WEB-U-334, WEB-E2E-234).** When you opened a Desktop's screen, the
  buttons stood where the picture was about to appear and dropped by its height when it came. A press on **Take over** in
  that moment did nothing, and the page didn't say so. Now the picture's place is kept from the start and says "The
  picture is coming…", so nothing under it moves.

### Upgrade notes

- **No database migration, and nothing new to set.** Gateway, web, runtime, Workstation and Desktop move together, by
  [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release). The runtime protocol is now revision 18;
  earlier runtimes go on working.
- **A task hears once its environment is this release's.** A sandbox that is running at the upgrade keeps its earlier
  runtime until it ends, and the agent then can't hear in it. The same holds for every task in an environment whose image
  wasn't updated.
- **A task that watches keeps its earlier environment until its watchers are stopped.** Until now eight hours were the
  limit. To give such a task this release's environment, press **Stop watchers** and ask the agent to start them again
  once its environment has ended.
- **Going back to 18.6.0 needs no restore, but the switch "This model can hear" has to go first.** 18.6.0 doesn't know
  it and doesn't start while a model has it: its log says "a stored model route has an invalid record". With the
  gateway stopped, [one command](deploy/README.md#upgrading-to-a-new-release) takes it out of every model ("Without
  restoring the database", at the end of "To go back"). To go back further, restore the backup.

## 18.6.0 (25 December 2026)

A feature release. You choose how much the agent thinks, for each task. Everyone can change their own password, and an
administrator can give someone who forgot theirs a one-time link. A task's page says when each message and answer
happened, and messages that wait for the agent stand in one block, with one **Stop and send now**. The agent knows
today's date where you are, says when a connector can't be used, and when a model provider refuses a task, the page
says why. A Desktop you take over is never closed under you, and no message is lost when a sandbox ends, the server
restarts or the database's disk is full. Six database migrations, and no runtime protocol change (revision 17, as in
18.5.0).

### Added

- **You choose how much the agent thinks, per task (ADR-0047; GW-U-300 to GW-U-302, GW-I-560 to GW-I-566, WEB-U-700 to
  WEB-U-706, WEB-U-708, WEB-E2E-220 to WEB-E2E-224, TK-U-056).** A model route could take a reasoning level, but every task on it
  got the administrator's default, and nobody could ask for a quicker or a more careful answer. Now a task has a
  **Thinking** choice beside **Model** and **Environment**, listing the levels its model allows, with the default
  marked; a model without levels shows none. The choice is kept with the task and changes between runs, like the model.
  Changing the model keeps the level when the new model has it, and otherwise goes back to its default and says so. An
  agent profile can set the level. Administrators still decide which levels each model allows, and the usage pages show
  the reasoning tokens a higher level costs. Existing tasks keep their model's default until someone chooses.

- **An administrator can give someone who forgot their password a one-time reset link (ADR-0043; GW-I-431 to GW-I-434,
  GW-I-440 to GW-I-442, WEB-U-574, WEB-U-575, WEB-U-593, WEB-E2E-166, INST-U-006).** Until now a forgotten password
  could only be reset on the host, and whoever helped chose the new password. Now an administrator makes a link for
  the person's account, which works once, for 24 hours by default (`[limits] reset_hours`), and is cancelled by a
  newer one, by Revoke, by disabling the account or when the password is changed another way. The links an
  administrator made also end when they are disabled or made a member (GW-I-464). The person opens it and chooses
  their own password; their sessions end everywhere, their API tokens keep working, and the change is in the audit
  with the administrator's name, never the link or a password. An administrator who has forgotten their own password
  runs `deploy/install.sh --reset-password <email>` on the host to get one (it runs the gateway's new `tqa-gateway
  reset-link <email>` in the installation). In the web, Settings › People has **Reset password…** in each other
  enabled person's row menu; the link is shown once and the row says when it expires, with Revoke. The link opens a
  page where the person sets the password twice and then signs in. The sign-in page says to ask an administrator for a
  link, and since nothing is emailed, the person's account page says who made the link and when, until they dismiss
  it. Its Password section keeps saying who last reset the password and when, which can't be dismissed, so whoever
  used a link can't hide it.

- **You can change your own password on your account page (GW-I-124, WEB-U-583 to WEB-U-585, WEB-E2E-168).** The
  gateway has accepted a change of a person's own password since GW-I-124, but the web had no form for it, so a person
  who knew their password still needed someone else to change it. Settings › Account now has a Password section: the
  current password, then the new one twice, with the same rules and checklist as choosing a password. A wrong current
  password, a weak new one or the same one again is said under its field, too many attempts says when to try again,
  and a change says that every other session ended; this one stays signed in, and API tokens keep working.

- **A task's page shows when (WEB-U-651 to WEB-U-654, WEB-E2E-200, WEB-E2E-201).** Nothing on the page said when you
  asked or when the agent answered. Now each message has the time the agent got it under it, and each answer ends with
  when and how: "Answered 10:47", "Stopped 10:45" or "Failed 10:45". Today shows the time alone, another day adds the
  day, another year the year, in your own time zone, order and clock. The whole moment, with the weekday and the time
  zone, shows on hover and on the keyboard's focus, and is what a screen reader reads.

### Changed

- **Messages waiting for the agent are one block, with one Stop and send now (WEB-U-645 to WEB-U-650, WEB-U-563,
  WEB-E2E-196 to WEB-E2E-199).** Each message you sent while the agent worked had its own line, "Sends when the agent
  finishes: …", with its own Send now and Cancel, though all of them go to the agent together as one message and any
  Send now sent them all. They now stand in one **Waiting to send** block over the message box, which says once that
  they go as one message when the agent finishes, and shows them in that order, in your words. **Stop and send now**
  says what it does: the run stops, the waiting messages go at once as one message, and a line then says so ("Sent now."
  when the run had already ended by itself); what the agent had done is kept. It stays wherever Send now was, also for a
  watcher's or another task's turn waiting alone. **✕** removes one message. A click on one of yours puts it back in the
  message box to edit, with its files: it keeps waiting as written until you send the edit, which then takes its place
  at the end of the line. If the agent finishes first, it gets the message as written, and sending the edit says so
  instead of sending both.

### Fixed

- **A message sent while the database's disk fills goes out once it can write again (GW-I-550).** When a write
  about a message's turn failed, for example on a full disk, the message could stay "being sent" for good: listed as
  sent, it never reached the task, and the task's sandbox counted as busy, past its lifetime and across a restart, so
  the workspace's other tasks waited too. The message now goes out once the database can write again, as long as the
  gateway isn't restarted before then; and a turn whose outcome was lost keeps its sandbox for three `io_timeout`s at
  most. Messages sent one after another before the agent answered the first are no longer lost: each waits for that
  answer, then they go together.

- **Opening an invitation link looks it up once (WEB-U-679).** After Join, the page read the used link a second
  time, and each lookup counts against the sign-in limit of ten a minute for each address.

- **An interrupted command no longer shows a wrong time (WEB-U-678).** A command cut off when its sandbox was
  lost showed the time until its step was closed, such as "sleep 240, Interrupted, 4182.46 s" after a 69-minute gap. An
  interrupted command now shows no time; finished and cancelled ones keep theirs.

- **When the model provider refuses a task, the page says why (LLM-U-059, CORE-U-052, WEB-U-722).** A refusal that came
  inside the provider's answer read "The model provider refused the request. Try again in a moment", with the code
  "protocol" and none of the provider's words. Each new message sends the same conversation, so it was refused again.
  The page now shows what the provider said, and advises another model.

- **A malformed PDF no longer ends the sandbox's runtime (PDF-U-003, TOOL-U-171, CORE-U-100, WEB-E2E-225).** Reading
  such a file, or drawing its pages for a model that reads pictures, could end the runtime's process, and with it every
  task in that sandbox. The agent now gets the file's text or hears that it is damaged, and the task goes on. The PDF
  engine stays at oxidize-pdf 5.7.0, with an upstream fix not yet in a release, pinned by commit.

- **What you change while a task's link is down counts from its next run (RT-I-085, RT-I-086).** When you switched off
  **Keep the sign-in for this task** in the seconds the gateway was restarting, the Desktop stayed signed in; a changed
  route's fallback routes, or a renewed certificate authority, didn't reach the task either. The sign-in now ends as
  soon as the link is back, or with the run that is going, and the next run has the rest.

- **The installer works behind an HTTP proxy (INST-U-011).** With `http_proxy` set and 127.0.0.1 not in `no_proxy`,
  the installer's own checks of the new gateway on this computer went to the proxy, and it stopped after three
  minutes saying that the gateway didn't answer, though it ran. Now the installer always talks to the gateway
  directly, and never follows a redirect away from it.

- **A web page of up to 20 MB previews in the Files panel (GW-I-573).** The limit was 2 MB, and an app the agent had
  built into a single HTML file was refused at 2.7 MB with "This page is too large to preview". An installation that
  set `preview_html_bytes` itself keeps its number.

- **"Watching" goes with the sandbox that watched (WEB-U-726).** When a sandbox was lost and a new one took its place, an
  open task page went on saying "Watching: 1", with Stop watchers, though nothing was running any more, until it was
  loaded again. The page now asks again for each new sandbox. When the sandbox was lost while the server itself was
  away, load the page once more.

- **The database no longer runs out of memory on a busy installation (GW-I-586).** Each of the server's 16 connections
  could load PostgreSQL's query compiler and keep about 21 MB for it, until the database's container reached its limit
  of 512 MB. On a computer without swap the database then dropped every connection and started again. It was so since
  18.5.0. The server's connections no longer use the compiler, and the request that called for it, made each time a
  sandbox connects, takes 16 ms instead of 310 ms on a large installation.

- **One sandbox without its network no longer keeps the gateway from starting (GW-I-572, GW-I-575, SBX-C-027, SBX-F-047).** When a
  running sandbox, a container or a microVM, was off its Docker network, every start of the gateway ended with an
  error about its missing address, and nobody could use the installation until it was removed by hand. Such a sandbox
  now counts as lost: it is removed, its task gets a new one with its files, and an open run goes on. A running
  gateway gives it two minutes to come back, with everything that runs in it, before it does the same; one that is back
  only after more than about a minute may need a restart of the server (Known issues). An engine that doesn't answer
  still ends the start, as before.

- **The agent knows when a connector can't be used, and tries it again (GW-I-484, RT-I-091 to RT-I-094, PROMPT-U-034,
  WEB-U-721, WEB-U-727).** When you hadn't added your key for a connector, or its service was down as the task began, the agent
  simply lacked its tools and nobody said why. It could look for another way in, or keep its own file instead. It is now
  told which connector is out and why, and says so; the task's page says it too, with a link to Keys when your key is
  what is missing. Add the key and write again: it counts in the same task.

- **A tool without arguments no longer stops a local model (LLM-U-058, TOOL-U-172).** With some model servers an agent that
  called such a tool, for example a connector's "who am I", sat at "Thinking…" for minutes, or was refused again and
  again for an argument it had made up, and its run failed. Such a tool is now sent in the way these servers can take, and
  a made-up argument is ignored.

- **A list that a short network cut left unread comes by itself (WEB-U-711, WEB-U-712, WEB-E2E-207, WEB-E2E-208).**
  When one request was cut, as when a laptop changes its Wi-Fi, its list went on saying "The server could not be
  reached. Please try again." until you pressed Try again, though the server answered everything else. Such a list is
  now read again as soon as the server answers. On a task's page the message about the models or the environments
  also lay on top of the helpers' strip, so **All helpers** couldn't be pressed; it now has a row of its own under the
  header.

- **A page whose files didn't all arrive says so, with a reload (WEB-U-643, WEB-E2E-195).** When one of a page's
  files didn't arrive while it loaded, for example when the connection dropped for a moment, its button could stay
  greyed out without saying why: Sign in on the sign-in page, Create administrator on the setup page. Now, after 10
  seconds, the page says "This page didn't finish loading." in your language, with a link that reloads it, and that
  if it still doesn't load you should close the tab and open the address again, as Safari can keep a lost file for
  the tab. The note goes away if the page finishes loading after all.

- **A connector whose server speaks an older MCP version works (RT-I-088).** The agent's side named the version
  2025-11-25 on every request, also on the first, where the version is still to be agreed. A server that speaks only
  2025-06-18 or 2025-03-26 and checks it, as the specification asks, answered 400: the task had none of that connector's
  tools, and nothing on the page said why. Now the server's answer decides the version for the rest of the session.

- **A run that waits isn't passed over when a sandbox ends at that moment (GW-I-491, GW-I-492).**
  With every place taken, a sandbox that ended just as the gateway gave out places could hand its place to another
  person's later message, ahead of a run that had waited longer. The gateway now decides from one view of the waiting
  line and the free places. An idle sandbox is also no longer asked to go when a place has just come free.

- **A hand-back notice says what really ended a Take over, and a desktop screen that stops answering no longer ends
  it at once (ADR-0039 section 6; GW-I-500 to GW-I-502, GW-U-268, PROTO-U-052, WEB-U-656, WEB-U-682, WEB-U-725,
  WEB-E2E-203, WEB-E2E-204).** Until now every end other than Hand back or a restart read "The desktop was handed back when its page
  closed", also when the desktop had stopped under you. The line now names the cause: the page closed or lost its
  connection, the desktop stopped unexpectedly, was replaced because the task's environment changed, or stopped; your
  access to the task changed; or the desktop's screen stopped answering. Hand-backs recorded before this release read
  "when its connection closed", since their cause isn't known. When the desktop's screen drops while the desktop still
  runs, you keep control for up to 60 seconds while it reconnects ("Reconnecting to the desktop's screen… You keep
  control."), and what you type meanwhile is dropped, never sent later. Another tab of yours opened meanwhile says at
  once "Another tab of yours has control. Reconnecting to the desktop's screen…". A cause the page doesn't know yet
  reads "The Take over ended after …". A new database migration adds the cause to stored notices.

- **Send again in the bar over the message box leaves what you are writing (WEB-U-658).** A message that wasn't sent
  stands in the bar over the box. Its Send again emptied the box, so a text you were writing there was lost; if the
  message was refused, its text replaced yours. Now the box keeps your text and files whatever happens to that message:
  it leaves the bar once it is sent or held for a running run, and if it is refused it stays in the bar and the page
  says why.

- **The keyboard's focus no longer falls to the page when a waiting message, a file or a chip goes (WEB-U-586 to
  WEB-U-592, WEB-U-594, WEB-U-596 to WEB-U-601).** A waiting message's **Cancel**, or a dropped one's **Send again** or
  **Dismiss**, pressed from the keyboard, took its row away and the focus with it, as did the **Send again** or
  **Dismiss** of a message that wasn't sent; so did a message's **Cancel** or **Retry** in the conversation while it
  waits for a slot or is sent again, and New task's **Retry** after a first message that failed. Now the message box
  takes the focus, as after **Send now**, and looks unavailable while the task still waits. Removing a file from a
  message moves the focus to the next file's remove button, or the previous one's, and removing New task's workspace or
  profile moves it to the other one; with none left the message box takes it. Removing a person from a shared key's
  **Who may use** moves it to the next or previous person, then to **Add a person**. In a new channel, removing a member
  moves it to the next or previous member's button, then the search box, and removing a file waiting to be sent to the
  next or previous file, then the message box. Removing a model's fallback moves it to the next or previous fallback's
  **Remove**, then to **Add a fallback**; removing someone from a shared workspace, to the next or previous person's,
  then the email box; and a ready-made internet list's **Add** or **Remove**, to its other button. A decision engine's
  **Set a budget** moves it to **Calls**, and **Remove the budget** back to **Set a budget**; dismissing a notification,
  to the next notification's **Dismiss**, or back to what had the focus before. Holding Enter down presses only the
  first button, so it removes one thing and never sends a draft. A focus you moved elsewhere stays there, and on a touch
  screen the box isn't focused, so its keyboard doesn't open. New task's workspace and profile keep their focus while
  the first message is sent, as before; a test now holds them to it.

- **A helper brought back with a fresh copy keeps its old copy until the new one is ready (GW-I-553).** When a lead
  brought a helper back with a fresh copy of its files, the helper's old copy was deleted as soon as the new copy was
  started. If the new copy then failed, for example because the files were over the workspace's quota, the helper was
  left with no files, and its earlier work was gone. Now the old copy is deleted only once the new copy is ready. If
  the new copy fails, the helper is back on its old copy with its files as they were, and the lead is told it couldn't
  start, as before; a restart of the gateway while the copy is made ends the same way.

- **A desktop you take over is never closed under you (GW-I-503, WEB-U-713).** When you pressed **Take over** just as the
  gateway was closing the desktop, because it had been idle, had reached its longest running time, or was to make room
  for another task, it closed all the same. It now stays, and the other task waits until you hand it back. A desktop that
  was already stopping could also be taken over for its last moments; the page now says that it is stopping.

- **Keep environment on holds when it is set at the last moment (GW-I-556, GW-I-557).** When you switched it on just as
  the task's idle sandbox was being closed, or was about to give its place or its workspace to a waiting task, the
  sandbox still ended while the switch showed as on. It is now checked once more at the moment the sandbox closes, and
  so is **Keep the sign-in for this task** on a desktop.

- **A message caught half sent when a sandbox ends is no longer lost (GW-I-558, GW-I-559).** When a task's sandbox ended
  for good while the gateway was handing it a message, after a restart, a lost connection or its longest running time,
  the message showed as sent and nobody ever answered it. The task's next sandbox now gets it, and never twice when the
  first had already taken it. If the sandbox stopped too often to be replaced, or was refused, or its next sandbox ended
  without taking the message either, the message says that it wasn't sent. A **Stop** caught the same way reaches the
  next sandbox, so a run you stopped doesn't go on there, and a message you stopped before anyone took it is not
  answered later.

- **A message caught by a restart of the gateway reaches the agent, also when the sandbox was due to be replaced
  (GW-I-555).** When the gateway stopped at the moment it handed a message to a task's sandbox, and the sandbox was past
  its `max_lifetime_seconds` at the next start, the message was never answered and the sandbox was never replaced. Now
  the message goes back to waiting, after three times `[limits] io_timeout` (30 s by default), and the sandbox's
  replacement gets it.

- **A message naming a file goes at once while the agent answers (GW-I-552).** On a task in a microVM, a message
  naming a file the task already had, sent while the agent was still answering, showed "Sending" for about 10 s, then
  "The request timed out. Please try again.", and wasn't sent. The gateway checked the file with the task's sandbox
  while holding the task, and the sandbox's own news of the answer waited for the task. The file is now checked
  first, so the message goes at once, and one the page sends again is still taken only once.

- **A task's header on a phone keeps two lines in every language (WEB-U-638, WEB-E2E-192).** On a narrow phone the
  Files and "…" buttons fell to a line of their own in Tamil, French, Malay and Vietnamese while the task worked, and
  in every language in a task with a desktop; a wait for a free slot took up to four lines, its place in the queue was
  cut, and nothing else told it. Now the title gives way first, then the state's word, and the buttons stay where they
  are. "Not sent", "Failed" and "Stopped" are never cut. A desktop task's Screen button stands after the model and the
  environment, whose names become icons where they don't fit. The place in the queue, an environment that was lost and
  when it restarts, and what a team's lead has yet to do now stand whole above the message box, on every screen; the
  header says "Waiting…", "Starting…" or, for a lead that stopped without finishing, "Stopped", and still reads the
  whole to a screen reader. French and Japanese have shorter words for a task that works, waits in line or starts.

- **A route's check passes when its model works (GW-U-303, TK-U-037).** The Models page said "Check failed" for a hosted
  reasoning model on Responses, and New task warned that "a task with it may fail", though its tasks ran: the check
  asked the model only to call its tool, and that model answered the tool's result with an empty answer every time. The
  check now asks the model to reply with what the tool returned, as a task's instructions ask for an answer, and the
  model passes. A model that still answers with nothing fails the check, as its tasks would.

- **"The server had a problem" goes by itself once the server is back (WEB-U-677).** When the server was away a
  moment, a page without a running task, such as New task, Channels or a settings form, kept saying so until somebody
  pressed Try again. The page now asks again every 5 seconds while the fault lasts; after a sign-out it does not.

- **The step and time warnings read right after the task's end (WEB-U-013).** "Step budget: 80 of 100 steps
  used" stood just above "The task reached its step limit", as if only 80 steps had been used. The warning now says
  when it came, "At step 80 of 100: the step limit is near", in every language.

- **The arrows in a team's messages keep one size (WEB-E2E-024).** On a narrow screen a long message squeezed
  its arrow to about two thirds of its width, so the arrows in the list had different sizes.

- **A database that stops starts again by itself, and the pages say why (DEP-U-008, INST-U-052, INST-U-053, GW-U-279 to
  GW-U-283, GW-I-545 to GW-I-547, WEB-U-672 to WEB-U-676, WEB-E2E-205, WEB-E2E-206).** When the database's disk filled,
  PostgreSQL stopped and stayed down after space was freed, until someone ran the guide's `up` again; every page said
  "Something went wrong. Please try again. Try again in 1 s.", and the gateway's log filled with the same warning. Now
  Docker starts the database, the gateway and web again by themselves (`restart: unless-stopped`; the installer's
  first start alone doesn't, so a failed one is read at once), each with at most 50 MB of log. A `503
  store_unavailable` carries a `reason` (`unreachable`, `disk_full`, `newer_database`), and the pages say it in those
  terms in all ten languages, with no countdown; a task that couldn't open opens by itself once the database answers.
  Plain `/readyz` answers within 1 second when the database can't be reached, and the background sweeps log one warning
  when it begins, at most one every 10 minutes, and one line when it works again. The guide's new part "When the
  database stops" says what to do.

- **A task's automatic title no longer shows Markdown marks (GW-U-085, GW-I-138).** When the model answered the
  title call with a heading, bold or code marks, the task list showed them as typed, such as "## Long report 1". The
  title now keeps the words only; a `#` or `__` that is part of a word, as in "C# build", stays.

- **A Markdown file in the Files panel reads as a document (WEB-U-022).** Its headings looked like plain text, its
  paragraphs had no space between them and its lists no bullets, in the panel and expanded; they now look as in the
  task's answers.

- **A new sandbox no longer takes over the watchers of the one before it (GW-I-537).** When a sandbox was lost, or was gone
  after a restart of the host, its watcher still counted as running in the replacement, which then never went idle and
  stayed until its lifetime limit. When a sandbox ended without recording its watchers' end, one that had started less
  than 30 seconds before the next sandbox counted as that one's: the task's page still said "Watching", and the task was
  told about that end a second time.

- **A watcher that starts in the instant its sandbox is lost is told of too (GW-I-541).** The gateway could note which
  watchers had ended while the lost sandbox's last event was still being stored. That watcher then counted as the new
  sandbox's: the task's page listed it, it kept the new sandbox from going idle, and the task never heard that it had
  ended. The gateway now waits for that event, and looks once more before it makes the new sandbox.

- **A sandbox's lifetime limit holds across restarts of the gateway (GW-I-520 to GW-I-528, GW-I-543, GW-U-270,
  GW-U-271).** After every restart the gateway counted each running sandbox's age from zero, so a sandbox outlived
  `[sandbox] max_lifetime_seconds` by any number of restarts. Its age now counts from its own start, and Settings ›
  Sandboxes shows that start and the time it stops. One that a restart finds past its limit goes then; a working one
  first gets the usual two minutes, and after a long time away those at work are replaced one at a time, oldest first. A
  Desktop you had taken over when the gateway stopped stays: its time counts from that restart, also over later ones.
  Sandboxes that run during the upgrade count from the upgrade, so it ends none early.

- **You get control of a Desktop only once your Take over is recorded, and a hand-back is recorded after it (GW-I-542,
  GW-I-544).** Control could come before the Take over was written down. If the gateway stopped in between, the next
  start didn't know you held the screen. And a hand-back right after a Take over, or a page closed just after it,
  could be recorded before it: the page showed the two the wrong way round, and the next start took the Desktop for
  one still held. A hand-back now waits for its Take over to be recorded, for at most ten seconds.

- **A running task keeps its keyed addresses after `rotate-host-ca` (ADR-0037 amendment 5; GW-I-529 to GW-I-531, GW-U-272
  to GW-U-275).** Tasks whose sandbox was made before the gateway took the new certificate authority up could lose every
  connection to a keyed address: after the restart when the sandbox was made between the command and that restart, and
  after a later one when the sandbox was older than `[sandbox] max_lifetime_seconds`. The gateway now keeps the previous
  authority for exactly the sandboxes made under it, and forgets it at the first start after the last has ended. Until
  then the command refuses to rotate again, unless you give `--now`.

- **A rotation cut part-way no longer stops the gateway (GW-U-276 to GW-U-278).** If `rotate-host-ca` was cut between its
  steps, for example by a restart of the container, the next start failed on the authority's files. The start and the
  command now finish or undo such a rotation and log what they did, and wait for each other. A key and certificate that
  don't belong together, with which every keyed connection failed, are replaced at the next start.

- **Deleting a workspace and a message to a task on it in the same instant both get their answer (GW-I-534).** The two
  could wait for each other, and after about a second one of them was refused with `store_unavailable` (503). The
  delete now takes the tasks before their workspace, as a message does, and says that the workspace is in use. A task
  that comes onto the workspace while it is being deleted is never deleted with it: the delete is refused with
  `workspace_in_use`.

- **A helper's start and a message to its lead in the same instant both go through (GW-I-533).** With agent teams on, a
  message sent to a task just as its agent started a helper could wait for the start while the start waited for the
  message. After about a second, one of the two was refused with `store_unavailable` (503). Every start of a helper, also
  of one brought back, now takes the task before its workspace, as a message does.

- **A task made on a workspace while it is being deleted is refused (GW-I-535).** A new task on a workspace that its
  person, or retention, deleted in the same instant could be stored after the delete: an active task on a deleted
  workspace. Its request now waits for the delete and is refused with `workspace_not_ready`.

- **Two deletes of one workspace at once leave one delete in the audit (GW-I-536).** The second waited for the first,
  then answered 204 too and wrote a second delete to the audit. It is now refused: the API answers 404.

- **Retention no longer deletes a workspace a task was just made on (GW-I-538).** With `retention_days` set, a sweep
  that reached an unused workspace while a new task was being made on it could delete the workspace and its files
  anyway, the task still active on it. The sweep now waits for that task and leaves the workspace.

- **A helper's copy a person was starting a task on is no longer deleted under it (GW-I-539, GW-I-540).** When a
  helper's task was deleted, or the helper was brought back with a fresh copy, at the moment its person made a task of
  their own on the helper's copy, the copy could be deleted with that task active on it. The copy now stays theirs.

- **`tqa-gateway`'s commands no longer mix their log lines into their answer (GW-I-434).** The gateway wrote its JSON
  log lines to standard output in every mode, so a script reading `reset-link` got a log line before the link. Now the
  commands run by hand (`check`, `healthcheck`, `reset-link`, `reset-password` and `rotate-host-ca`) write their log
  lines to standard error; the running gateway still writes them to standard output, where log collection reads them.

- **The installer asks for the first administrator's password twice (INST-U-054).** It is typed unseen and was asked
  once, so a typing slip made an account nobody could sign in to. Two that differ are now said, and both are asked
  again.

- **`tqa-gateway reset-password` says a refused password in words, and counts as the account's last reset (GW-U-304,
  GW-I-443).** A weak password was answered with `new_password (password_weak)`; the command now names the rules and says
  that nothing was changed. The guides' commands for resetting a password and replacing the host-key authority name the
  installation's folder themselves: after `deploy/install.sh` they failed with "couldn't find env file: /compose.env".

- **A restart of the server reads the same in every task (WEB-U-709).** A finished step's summary said "the connection
  dropped, retried once" when the restart cut the model call, and "a model request failed" when the server refused it on
  its way down. Both now say that the connection dropped.

- **The installer checks the test model too (INST-U-055).** It said that the test model needs no check, while Settings ›
  Overview counted it as "not checked". The installer now runs the same check as for a model server, for a few seconds
  at most; a slow test model never holds an installation up.

- **The installer names each image while it pulls (INST-U-056).** It said "Pulling the release's images (a few
  minutes)…" and then nothing until the last one was there. Now it says each as it starts, such as "Pulling the web app
  (3 of 5)…".

- **The install guide says how to add Desktop later, and how to remove the images (INST-U-057, INST-U-058).** "Adding
  Desktop or Workstation to an installation" is one place with the pull and the gateway's restart; the desktop guide
  links to it. "Removing the images" gives a command for this product's images only, since `docker image prune` left
  them all; it stops while an installation on the host still needs them.

- **With the test model, tasks are named after what you asked (TK-U-059).** Every task of a first try was called "I'll
  create the project", so they couldn't be told apart in the sidebar. The scripted test model now names each by its own
  first words.

- **Add a site takes a web address (WEB-U-710).** In Settings › Internet access, a pasted `https://www.example.com/docs`
  was refused with "Enter a host name or address". The field now shows its host, `www.example.com`, before you save, and
  says when a path or a port is left out: a rule covers the whole site.

- **The agent knows today's date, where you are (PROMPT-U-033, RT-I-090, TOOL-U-173, GW-I-570, GW-I-571, SBX-C-026,
  SBX-F-046, WEB-U-720, WEB-E2E-226).** An agent asked to note a sale made that day could date it months earlier, since
  nothing told it the date. Your browser now sends your time zone with each message, and every run says the day it is
  there; the `date` a command prints is in the same zone. A task that runs over midnight keeps its date until its next
  run. The zone is kept with your account and changes when you travel, for a task's sandbox from its next start. A
  person whose zone isn't known yet, such as one who only uses the API, gets the date in UTC, and the agent says so.

- **On a Desktop the agent is told which browser it has (PROMPT-U-035, WEB-E2E-227).** When a site refused a sign-in and
  the person asked for Google Chrome, or insisted on it, the agent downloaded Chrome into the workspace. It is now told
  that the Desktop's browser is Chromium, which opens what Chrome opens, and that no other is needed: after a refused
  sign-in, or asked once for Chrome, it stays with Chromium. If you insist on Google Chrome itself, it still installs it.

### Known issues

- **A task whose sandbox lost its network for more than about a minute can stay without an answer after the network is
  back, on Docker and on microVMs.** The sandbox doesn't notice that its connection ended, and a message sent
  meanwhile waits. It was so before this release. Restart the server, then send the message again: the task gets a new
  sandbox, and its files are kept. Without a restart the message waits until the sandbox reaches its lifetime limit (8
  hours by default).

- **Our disk speed check of a task's folder missed its limits in some runs (PERF-012).** On our test computer, writing
  one large file in a Docker task reached 74 %, 74 % and 84 % of the computer's own speed in three runs (the limit is
  80 %); small writes in a microVM reached 73 %, 72 % and 71 % (the limit is 70 %), and 65 % and 26 % in two more
  runs that followed, or ran beside, other heavy work on the same disk. Nothing in this release touches a task's disk:
  Docker's settings for it are the same as in 18.5.2, and so are the microVM's programs, file for file. Measured
  alone, Docker's writes reached 95 %. The check itself gets a control and an equal start for both sides in a
  coming fix release.

### Upgrade notes

- **Gateway, web and runtime move together.** Follow [Upgrading to a new
  release](deploy/README.md#upgrading-to-a-new-release): pull this release's images with your installation's options
  (`deploy/pull-images.sh --workstation --desktop` where they are used), point `compose.env` and `gateway.toml` at
  them, and start it again. A sandbox that is running at the upgrade goes on with its earlier runtime until it ends;
  each task gets the new runtime, and with it today's date and the thinking level, with its next sandbox. Nothing new
  to set in `gateway.toml`.
- **Six database migrations (0114 to 0119).** Each adds a table or a column, or lets a column hold one more word;
  none rewrites a table. Back up the database
  first: an earlier release refuses a database with migrations it doesn't know, so going back means restoring the backup.
- **With microVMs**, the gateway builds each environment's root filesystem for the new runtime image as it starts. The
  VM host image's files are unchanged since 18.4.0: leave `[firecracker] vmm_image` as it is.
- **Reload pages that were open during the upgrade.** A task page of the earlier release goes on working, but a panel it
  hasn't opened yet may say "This panel could not be displayed", and when a Take over on it ends it may say "The
  transcript contains an invalid event. Reload to retry." once. Its code is the earlier release's. Reloading the page is
  enough, and nothing is lost.

## 18.5.2 (21 December 2026)

A fix release: a model route's page keeps every setting it has, a first installation that meets something odd says
what it is and how to go on, and a start whose database migrations are slow but making progress goes on instead of
stopping. No database migration and no runtime protocol change (revision 17, as in 18.5.0): upgrade in place.

### Fixed

- **A route's page keeps every setting it has (WEB-U-680).** "Instructions go as" and "First response within"
  opened on their defaults on the route's page, and saving any other change there set them back to the defaults.
- **A new installation or an upgrade no longer stops while its database migrations are making progress (GW-I-494,
  GW-I-504 to GW-I-509, GW-I-511, GW-I-512, INST-U-012).** All the migrations of a start shared one `io_timeout`
  (10 s by default), and each statement had the same bound, so on a busy disk a new installation's gateway exited at "a
  start-up step timed out (step database migrations)" while every migration was still working, and a second gateway
  gave up waiting for the first one's. Now only a start that makes no progress for three `io_timeout`s ends that
  way; the log says how many are done, of how many, and every `io_timeout` that one is still working, naming the
  migration in work by its number and description, as does the line of a start that ends that way. A start that
  is stopped or killed during a migration leaves nothing that the next start waits for, a stop ends the start at
  once, and the image's health check waits 10 minutes for the gateway to serve, so `docker compose up --wait`
  doesn't report a gateway that is still migrating as unhealthy. While the stack starts, the installer says how far
  the migrations are ("Updating the database: 26 of 103").
- **A start whose database migration fails says why (GW-I-513, INST-U-013).** The gateway logged only "the store is
  unavailable", whatever had happened. Now it logs which migration failed, when there is one, the database's error
  code and a reason in plain words, never the database's own message. The installer turns a full disk into "free
  space on it, then run the installer again". Going back to an older release without restoring the database first
  now says that a newer release made it; the installer names both ways on, starting the newer release again or
  restoring the backup made before the upgrade, and the upgrade guide's way back points to the restore.

- **The deploy guide says how to remove an installation for good (INST-U-014, INST-U-015).** Until now it said only
  how to stop one. Its new section "Removing an installation" lists the installations on the computer, checks the one
  you name, and removes its containers, database, sandboxes and networks, then its folder. Every step finds them by
  Docker's labels, never by a name, so another installation, or one made by hand, is never touched; each step stops
  before it removes anything when something isn't as expected, and can be pasted again. It says what to copy first to
  be able to come back, and that the images and your backups stay.

- **A second installation can't take the first one's name any more (INST-U-010).** An installation is its Compose
  project, named by `--name`, or `tqa` without it. A second installation with a name already used replaced the first
  one's containers and met its database with another password, so neither answered until the first was brought back
  by hand. Now the installer refuses before any question, download or file, and says which folder and port the name
  belongs to, also when that installation is stopped, or when only its database volume or networks are left.
- **A first start that ran out of time on the database's set-up says so (INST-U-009).** On a busy or slow disk the
  gateway's first start can stop when the database migrations make no progress for a while. The installer then said
  "Once the cause is fixed, run deploy/install.sh again", though there was nothing to fix. Now it says that the set-up
  didn't finish in time, that what it did is kept, and that running it again goes on from where it stopped.
- **A rerun after a failed first start keeps the administrator it was given (INST-U-008).** The installer said that it
  kept the answers given, but asked for the first administrator's email and password again, and with `--yes` and
  no terminal the rerun couldn't finish. Now the first run keeps the email and the password file's full path (never
  the password), and the rerun it prints finishes without a question and says which answers it kept. A password that
  was typed, or given through a pipe, isn't kept and is asked again, and only it; options given to the rerun win.
- **The installer stops when its input ends, instead of asking for ever (INST-U-007).** Run without a terminal (over
  `ssh -T`, from a script or CI), a question that got no answer was asked again and again: one run printed the same
  line millions of times, gigabytes in a few minutes, until the disk filled or someone stopped it. The password
  question ended in a traceback instead. Now the first question without an answer stops it with exit 2 and says to
  run it in a terminal or give the answers with their options; an installation left unfinished keeps its files and
  says how to finish it.
- **A first installation that meets something odd says what it is (INST-U-016 to INST-U-021).** Reported by a person
  who followed the guide as a new customer.
  - `--model` (or `--key-file`, `--context`) without `--model-url` installed the scripted test model with `--yes`, and
    `--fake-model` silently won over a model server's address. Both are refused now, naming the option.
  - Ctrl+C ended in a traceback. Now it says what is left and how to go on; a folder half written goes.
  - A folder that can't be used (a file in its place, a parent you can't write in) is refused at once, not with a
    traceback or after the download. An empty `compose.env` isn't called an installation any more.
  - Printed commands work for a folder with a space in its name.
  - A taken `--port` is refused before the first question, which couldn't change it; and a port that was just released is
    free at once, not after a minute.
  - The guide's step 1 no longer replaces the image lines that step 0 printed, names the runtime's right revision, and
    says that a model server isn't needed to try it.

## 18.5.1 (20 December 2026)

A fix release: a Desktop you take over stays yours until you hand it back, and taking access away stops that person's
agents at once. The gateway always starts again, however many tasks want to go on, and what you ask for goes on when you
leave the page. No database migration and no runtime protocol change (revision 17, as in 18.5.0).

### Fixed

- **A Desktop you take over stays yours until you hand it back (GW-I-498).** The gateway counted a Desktop's idle time
  from the end of its last run, even while you held its screen, so a few minutes into a Take over it could stop the
  Desktop under you, as idle. A long Take over could also reach the installation's lifetime limit and end the same way.
  The page then said it had been handed back because its page closed. Now nothing the gateway does by itself ends a
  Take over: only your Hand back, closing its page, a change of your access or a restart of the gateway. Once you hand
  it back, the idle time counts from then, so the Desktop isn't stopped the moment you give it back. If it went past the
  lifetime limit meanwhile, a message you sent during the Take over goes to the Desktop that replaces it.
- **A Desktop you take over no longer gives its workspace to another task (GW-I-499).** When another task on the same
  workspace got a message while you held a Desktop's screen, the gateway handed that task the workspace and stopped the
  Desktop under you. Now the other task waits for the workspace until you hand the Desktop back, however long you take,
  and what you wrote to the Desktop's own task meanwhile goes first. Deleting the workspace yourself still stops it, as
  before.
- **The gateway always starts, however many tasks want to go on (GW-I-478, GW-U-264, GW-U-265).** When more tasks had
  an unfinished run than `[sandbox] max_live` has places, or `max_live` had been lowered below the number of running
  sandboxes, the gateway stopped at its start with "gateway capacity is temporarily unavailable", and at every start
  after that, until `max_live` was raised. Now every sandbox that runs keeps its place, and the other tasks wait for one
  and go on by themselves, in the same queue as messages: the person with the fewest running sandboxes first, then
  whoever began to wait first. The same holds for a task over its person's `per_user`, and for one whose sandbox reached
  its lifetime while somebody else took the place: both used to stand still until someone wrote to them. Known limit:
  where tasks share a workspace, one that always has its next turn queued can keep another's unfinished run waiting.
- **After an upgrade, tasks in microVMs start again by themselves where new workspaces run in Docker (GW-I-468).** An
  upgrade brings new environment images, and each needs its microVM file system built. The gateway did that as it
  started only where new workspaces run in microVMs. Where an administrator had gone back to Docker and some workspaces
  stayed in microVMs, their tasks answered "The task's environment couldn't be started" until somebody pressed Build
  them now in Settings › Environments. Now the gateway builds them wherever a workspace still runs in a microVM.
- **A message whose environment couldn't start stands in one place (WEB-U-637, WEB-E2E-193).** It stood in the
  conversation, in the bar over the message box and in the box itself, each with its own way to send it, and sent from
  the box it was still listed as not sent, so it could go twice. Now it is in the conversation, whole and with its files,
  with why it wasn't sent, what to do next, Send again and Dismiss, also after a reload and in another tab. If you had
  left the page, the notice says the same and leads there. Sent again, it goes once, and it stays there while it is
  refused, as when its decision engine is switched off. Once a later run has started, it moves to the bar.
- **A channel you were taken out of says so (WEB-U-635, WEB-E2E-190).** Its open page went on looking as if it were live, and tried
  to follow it again every 5 seconds without a word. Now it says that the channel isn't there for you, and follows it
  again if you are added back. While the gateway can't be reached, the page and what you are writing stay; a channel or a
  task that you were told isn't there for you doesn't come back for that.
- **The desktop panel leads to sign-in when your session has ended (WEB-U-636).** It said it was reconnecting until
  another part of the page noticed.
- **What you ask for goes on when you leave the page (WEB-U-625, WEB-E2E-186).** The app cancelled a request when its
  page was left before the gateway had answered. Send a message and open another task at once, and the message was
  neither in the task nor in the box; press Stop and leave, and the agent went on; leave New task too early, and an
  empty task stayed. Now everything you asked for goes on: messages, Stop, Send now, New task with its files, sharing,
  renaming and the settings. A message, Stop and Send now also go through when you reload the page or close the tab
  (a message of up to about 8,000 characters); a new task needs the tab until it has opened. If a Stop or Send now
  fails after you left, a notice on the page you are on says so and leads back to the task.
- **A message that can't be sent after you left the page isn't lost (WEB-U-626, WEB-E2E-186).** It is back in its message
  box, before anything you have written there meanwhile, and a notice on the page you are on says so. When the
  connection was lost, the app first asks again by itself, as the same message.
- **An existing task opens at its end, without its history scrolling by (WEB-U-580, WEB-E2E-167).** A task page
  receives a task's history a part at a time, and it showed each part as it came, so opening a long task ran its
  content from the beginning to the end; touching the scroll wheel meanwhile could stop it part-way, with "Jump to
  latest · 99+". The page now shows its loading placeholder until the whole history has arrived, then opens at its
  end. A task that never ran opens at once, and a very long history on a slow link that takes more than 10 seconds
  shows as it comes, as before.
- **A task opened again still says why its last message wasn't sent (WEB-U-611, WEB-E2E-176).** When a message failed to
  start, the page said why and what to do. After a reload, or in another tab, those words were gone as soon as the
  task's history had loaded, and only a small line in the header was left. They now stay until the next message goes.
- **Stop works while a long task still loads (WEB-U-617, WEB-E2E-180, GW-I-466).** Opened over a slow connection while
  its agent worked, a long task could take many seconds to load its history. Until then the header and the message box
  followed old turns as they passed by, and Stop went out for one of those: nothing said so, and the agent worked on.
  The page now says at once what goes on now, and Stop and Send now stop the turn that is really running, also when the
  connection drops on the way. For this, one task's own read (`GET /conversations/{id}`) names that run in `run_id`.
- **An open task or channel stays on the screen while the server can't be reached, and comes back by itself
  (WEB-U-622, WEB-E2E-183).** Where the installation is behind a proxy, the proxy answers with an error while the
  gateway restarts. An open task then gave way to "The server had a problem. Please try again.", with the message
  being written lost, or said "The live connection is closed." until it was reloaded. A channel gave way to "The
  channel could not be opened." whenever its reader came back to the page while the line was down, as when a laptop
  wakes. Now both stay as they are, with what was being written. A task says "Reconnecting to the task…" and goes on
  within seconds of the server's return. A message sent meanwhile says that the connection was lost and to retry, no
  longer that the gateway refused it. A task or a channel that was deleted, or that the reader may no longer see,
  still says so.
- **A settings form being filled in stays while the server can't be reached (WEB-U-624, WEB-E2E-185).** Going to
  another window for a key or an address and coming back while the gateway restarted, or while the line was down, put
  "could not be loaded" in the place of the whole form: a model, an agent profile, an environment, a shared key, a
  connector, a decision engine, a site or a limit, with everything typed lost. The form now stays, and so do the boxes of
  who may use a shared key, and the question before an environment or an agent profile is deleted, which used to come
  back by itself later. A list with nothing open still says that it couldn't be read, with Try again.
- **In Safari, a dropped connection no longer breaks an open task or hides a channel's message (WEB-U-620,
  WEB-E2E-182).** When the connection dropped while something was arriving, for example as a phone left the Wi-Fi,
  Safari joined the half it had to the first thing that came after it was back. An open task then said "The transcript
  contains an invalid event. Reload to retry." and no longer followed its agent, and a channel left out somebody's
  message until the page was reloaded. The page now fetches what was cut off again, by itself.
- **One agent that can't be woken no longer keeps the others from answering (GW-I-470).** When a channel's agent had a
  full workspace, for example, the agents after it in the channel were never woken by a post, agents in other channels
  could miss a wake as well, and in an agent team the helpers waited behind their lead. Now each agent is woken for
  itself, and the one that couldn't be is as soon as it can.
- **A stopped watcher is said where it happened (WEB-U-630, WEB-E2E-189).** After an answer, "Watcher w1 was stopped with Stop watchers." stood above that answer,
  as if it had come before it. It now stands below it, as does a watcher that ended by itself once the answer was there.
- **Settings › Environments says by itself when an environment is ready for microVMs (WEB-U-631).** After an upgrade the gateway builds the microVM file systems as it starts. A page
  opened a moment before went on saying "Not ready for microVMs yet" until it was reloaded, and offered to build what was already built. It now looks again every 10 seconds while one waits.
- **The choice of where tasks run stays while the server can't be reached (WEB-U-633).** Settings › Environments reads that choice again every few seconds while a microVM file system
  waits or is being built. If the gateway couldn't answer once, as while it restarts, a choice not yet saved was gone, and Save's question with it. Both now stay.
- **When the server no longer answers, the app says so and offers a reload (WEB-U-629, WEB-E2E-188).** A browser that stops trusting a server, for example because its self-made
  certificate was replaced, fails every request of a page that is still open. The page said "The server could not be reached. Please try again.", and Try again changed nothing: a browser
  shows such a problem only when the page itself is loaded. After 8 seconds without any answer the app now says so once, with **Reload the page**; a message not yet sent is still there
  afterwards. The notice goes by itself when the server answers again.
- **What an administrator saves in Settings is in force within seconds, always (GW-I-469).** If the page was closed or the
  database was too slow at the very moment of saving, a removed website or model, or any other setting, was stored and
  shown as changed while agents went on with the old one, until another setting was saved or the gateway restarted. Now
  the gateway compares the stored settings with those in force every 5 seconds and puts a missed change into effect.
- **A message starts its agent even when its sender's connection drops as it is stored (GW-I-467).** If a tab was closed
  or a phone lost its network in just that moment, the message stood in the task and its agent never started, until the
  next message there or a restart of the gateway; the task also kept one of the places for running agents. It took a
  moment to hit: milliseconds, longer on a busy disk. Now the gateway finds such work within a second and starts it.
  Messages to an agent that was already running arrived before too.
- **When one task can't answer another, you hear of it (GW-I-471, GW-U-262).** Two of your tasks may send each other
  three messages in a row without you, and a task has a limit for each hour. When an answer was refused for one of
  these, the task that had asked waited for it and said nothing more, however long. It is now told that no answer comes
  and why, so it tells you what it has and what is missing. The refusal itself says which task has used up its hour.
- **An agent team's messages are read again after a short fault (WEB-U-640).** The lead's page read its team and the
  team's messages once. If that one read failed, for example because the connection dropped for a moment, an ended
  team's page said "The team's messages couldn't be read." until someone pressed Try again. While a team still ran, a
  read that kept failing was sent again and again without a pause. Now the page tries up to four times more, waiting a
  little longer each time, and says so from the second failure on. Try again reads at once.
  Messages that are already there stay while a later read fails; they were all taken away before.
- **Running watchers and waiting messages don't go missing after a short fault (WEB-U-641).** If the page couldn't read
  them once, it showed none until something changed again, without a word. The Watching line, with Stop watchers, could
  go away while the watchers ran on. Now the page tries up to four times more, and keeps showing what it last read.
- **A PDF opened wide while it still draws no longer says that it couldn't be loaded (WEB-U-639, WEB-E2E-194).** Expand,
  Full width or the divider draws a PDF's pages again at the new width. When that came while the pages were still being
  drawn, or just after, the Files panel could show "This PDF couldn't be loaded. Download it to open it." until the file
  was opened again, although nothing was wrong with it. Now the new drawing waits for the one before to let go,
  at most 5 seconds.
- **Taking a workspace away from someone stops their tasks on it (GW-I-461, CORE-U-099).** When an owner removed a
  person from a workspace, or lowered them from "Can edit" to "Can view", the tasks that person already had there went
  on: a run kept reading and changing the owner's files, and so did their next message, a watcher, a message from
  another task, or a channel. Now a run that is going is stopped within seconds, what waits is withdrawn, and a new
  message is refused until the workspace is shared with them for editing again; nothing from before goes out then. The
  gateway writes none of their files into the workspace either. Tasks that an earlier release left running are stopped when the
  gateway starts. A file being written at that moment may be left half written. The API answers a refused message with
  403 `workspace_edit_required` and gives the same code as `cannot_run` on the task. In microVMs, someone with
  "Can view" is told with 409 `workspace_editor_needed` when no editor's sandbox is running to read the files.
- **Disabling someone's account stops their agents too (GW-I-444).** Disabling signed the person out, revoked their API
  tokens and stopped their agent teams, but a task that was working went on, a watcher or another task could still wake
  one, and a channel could still start their agent. Now every run of theirs is stopped within seconds, whatever waited
  is withdrawn, and nothing of theirs runs until they are enabled again and something new is written; a message sent at
  the very moment they are disabled may still start a sandbox, which runs nothing and is gone within seconds. Their
  tasks, files and
  workspaces stay, and a colleague's task in a shared workspace goes on. The question before Disable says it. Runs that
  an earlier release left going are stopped when the gateway starts. A file being written at that moment may be left half written.
- **A person who is removed from a channel, or leaves it, takes their agents along (GW-I-463, WEB-U-634).** Their
  agents stayed members until now: they were still woken there, and through them the person could still read what was
  posted. Now the agents leave with their person, and a wake that was still waiting goes too, also when one agent is
  removed or the channel ends. To-dos they had taken on and not reported back on are free for others again. The
  questions before Remove and Leave say it. Agents that stayed behind before the upgrade are still there: look through
  your channels' **Members** once, where each agent shows whose it is, and remove those whose person has left.
- **A to-do for every voting member keeps a place for each of them (GW-I-474).** When someone reported back on it and then
  left the channel, or was set to Reads only, their report took the place of someone who stayed, who was told that the
  to-do was taken. Now everyone who votes has their own place. Someone set to Reads only also gives up the to-dos they
  haven't reported back on, so others can take them; until now such a to-do stayed taken.
- **An open page never shows one person's work to the next (WEB-U-657).** When someone signed out and another person
  signed in, in another tab of the same browser, a page that was still open kept the first person's task list and the
  text in its message box. Now such a page loads anew as soon as it learns who is signed in, and the text goes with
  the old page: the next person never sees it, and it isn't kept. Nor is a message or a new task that the page was
  still asking for sent as the next person's.
- **An invitation stops working with the administrator who made it (GW-I-462, WEB-U-632).** An administrator whose
  account was disabled, or who was made a member, kept their open invitations: for up to 7 days by default, such a
  link still made an account, also one for an administrator. Now their open invitations are revoked at that moment, and
  stay revoked if the person becomes an administrator again. Links that were left open this way before the upgrade
  stop working as well, and the list no longer shows them as pending. Look through your people once, the administrators
  first, under Settings › People: an account made with such a link before the upgrade stays.
- **A sandbox that reconnects while the gateway is still storing its last step no longer reconnects twice
  (GW-I-430).** If the sandbox's connection came back while the gateway was still storing a step the agent had sent on
  the old one, the new connection could be told that step wasn't stored yet. The sandbox sent it again, the gateway
  refused the copy, and the sandbox reconnected once more, with a misleading error in the gateway's log. Now the
  gateway accepts a copy identical to the step it stored, without showing it on the open pages a second time; a
  different step under the same number is still refused.
- **The message box stays focused when you send while the agent works (WEB-U-579, WEB-E2E-165).** After you sent a
  message with Enter or **Send after this** while a run was going, the box lost the keyboard's focus, so you had to
  click back into it to type the next one. Now it keeps the focus while the message is sent, looking unavailable for
  that moment, and you can type on as soon as it's gone. The same holds while the box waits for anything else: a task
  waiting for a free slot, starting, or working with no messages held; the box keeps the focus, says why it takes no
  text, and takes it again once the wait ends, also when a new task's first message, sent from New task, waits on the
  task's page. The "+" button, **Send now** and a file's remove button keep their focus the same way. If you move elsewhere meanwhile, the box waits as before.
- **Ten translated sentences are whole again (WEB-U-606).** Nine Thai, Tamil and Korean sentences had letters of another
  language in them, such as a Russian word in Thai, and a Thai one told you to ask a teacher, not the task's owner, to
  share a task. A test now keeps every language to its own script. The administrator's guide no longer says that an
  agent profile has rules, which went in an earlier release.
- **What you wrote stays in its message box until you send it (WEB-U-623, WEB-E2E-184).** Opening another task, the
  browser's Back button or a reload emptied the box without a word. Now the text is there when you come back, in a
  task, on New task and in a channel. It is kept in that browser tab only, for up to 12 hours; it goes when you send
  it, empty the box, choose New task again on New task, delete the task or sign out. Attached files aren't kept, and
  the box says so.
- **What you were writing is back after you sign in again (WEB-E2E-173, WEB-U-607, WEB-U-608).** When your session ended while you
  wrote a message, the page went to sign-in and the text was lost; a message you had just sent could look sent when it
  wasn't. Now the text is back in the same box, in a task, on New task, in a channel and in a thread. It is kept in
  that browser tab only, for up to 12 hours; Sign out removes it, and another person who signs in there never sees it.
  Attached files aren't kept, and the box says so.
- **A message you send while a working task is still loading shows at once (WEB-U-610, WEB-E2E-175).** On a slow
  connection the box emptied and the message was nowhere on the page until the task's history had loaded, so it looked
  lost and people could send it twice. It had been accepted. Now it's listed right away above the box as "Sends when
  the agent finishes".
- **A message that waits for the agent can be read, on a phone and in every language (WEB-E2E-177, WEB-U-613).** It shared one
  line with the words that say what it waits for and its buttons, so on a narrow screen you saw "Send…" or, in Tamil and
  French, nothing of it, and Cancel ran past the edge of the box; in Tamil even a wide screen showed one letter. Now
  a phone gives the message its own two lines with the buttons below, and wider screens always show how it begins.
  Several waiting messages scroll in their own place, so they no longer push the page's header and the box away.
  The list goes to the message you just sent.
- **In French, a line no longer starts with a lone ":" or "?" (WEB-U-612).** French puts a space before : ; ! ? and %,
  and the page could break the line at it, so on a narrow screen the mark stood alone on the next line. About 440
  French texts now keep each mark beside its word.
- **Small things on the task and Usage pages read right (WEB-U-614 to WEB-U-616, WEB-E2E-178).** The Usage table's
  "Share" column was headed "to share", as on a button, in eight languages. Percentages are now written the same way
  on every page, as each language writes them: "60%" in English, "60 %" in French and Spanish. When an environment
  couldn't start, the page said so twice in different words, close against the first message; now the red text alone
  says it, with room around it. A lone "·" no longer stands beside a finished task's title. And on a phone, the
  details of another person's task, as an administrator sees them, stay inside their card, with each label above its
  value. In the menu of a channel's agent, "Open task" read like "opened task" in six languages (WEB-U-627).
- **A part of the app that couldn't load comes back when you try again (WEB-U-618, WEB-U-619, WEB-E2E-181).** If the
  connection dropped just as a part of the app was loading, that part stayed away until you reloaded the page: Try
  again showed "This panel could not be displayed." however often you pressed it. On a phone, pressing the menu at
  such a moment took the whole page away, and the text you had typed with it. Now Try again really asks again, and a
  menu or a question that can't open says so in a notice and leaves the page, and your text, as they were. A message
  that couldn't be sent no longer reads "Not sent. ." for a moment. On a phone, a notice's words are no longer cut
  short.
- **An agent is told which model it runs on (CORE-U-098, PROMPT-U-032).** Nothing the agent read named its model, so
  when asked it guessed, and could answer with another vendor's name. Now each call to a model ends its instructions
  with one line that names the model and the route, as the administrator wrote them, and nothing else about the route.
  When a task falls back to another route, the line names that one. The answer is still the model's own: now and then it
  gives only its family's name, such as "I am Qwen."
- **An agent that has sent its task messages for the hour is told when it may send again (TOOL-U-170, RT-I-082).** Past
  `[tasks] task_messages_per_hour`, `send_to_task` was refused without saying how long the limit lasts. Now the agent
  is told that nothing was sent and in about how many minutes to try again.
- **The admin guide no longer says that people change their own password in the app.** It sent them to their account
  page, which has no form for it yet. The guide now says that an administrator sets a new password for them from the
  host, with the command it already gave.

### Upgrade notes

- **Gateway, web and runtime move together.** Follow [Upgrading to a new
  release](deploy/README.md#upgrading-to-a-new-release): pull this release's images with your installation's options
  (`deploy/pull-images.sh --workstation --desktop` where they are used), point `compose.env` and `gateway.toml` at
  them, and start it again. The runtime protocol revision is still 17, so a sandbox that is running at the upgrade
  goes on with its 18.5.0 runtime until it ends; each task gets the new runtime with its next sandbox. Nothing new to
  set in `gateway.toml`.
- **With microVMs**, the gateway builds each environment's root filesystem for the new runtime image as it starts, now
  also where new workspaces run in Docker. The VM host image's files are unchanged since 18.4.0: leave `[firecracker]
  vmm_image` as it is. Another ID there makes every root filesystem built so far outdated, and a task that was working
  during the upgrade, or whose environment is switched off, then can't start.
- **No database migration:** going back is pulling 18.5.0's images and starting again. Back up the database first all the
  same, as the guide's step 1 says, which now also checks that the
  backup can be read.
- **Once after the upgrade**, look through **Settings › People**, the administrators first: an account made before the
  upgrade with an invitation from an administrator who had been disabled or made a member stays. And look through your
  channels' **Members**: agents whose person had left before the upgrade are still there; remove them.
- **API clients:** `GET /conversations/{id}` names the running run in `run_id`. A message refused because the sender may
  no longer edit the workspace answers 403 `workspace_edit_required` (the same code as `cannot_run` on the task); in
  microVMs, someone with "Can view" gets 409 `workspace_editor_needed` when no editor's sandbox is running to read the
  files.

### Good to know

- **A Take over pressed in the very moment another task on the same workspace gets a message can still come too late.**
  The gateway has then begun to hand the workspace over, and the Desktop stops as it did before. The window is a few
  milliseconds; take over again once the other task has finished. 18.6.0 closes it.
- **When every place is taken, a Desktop whose agent has just finished closes for a waiting task.** It always did. To look
  at it or take it over later, switch on **Keep environment on** in the task's ⋯ menu first. A Desktop you have taken over
  is never closed for another task.
- **After the server was away, the task list can go on saying "The server had a problem. Please try again."** The tasks are
  there and nothing is lost; press **Try again** beside it, or load the page again. This isn't new in 18.5.1, and 18.6.0
  corrects it.
- **The very same words sent again in a reopened task can wait for nothing.** It takes three things together: the
  answer to your first message gets stuck on its way, as when the Wi-Fi changes; you leave the task and open it again;
  and you send exactly the same words once more. The second message isn't run then, and the box says "Sending…".
  Nothing is lost: load the page again and send it. This is new in 18.5.1, and 18.6.0 corrects it.
- **A message you sent again can still be listed as not sent.** When you press Send again and leave the task at once,
  and the server can't be reached at that very moment, the app asks again by itself. The message then goes, but its
  old card stays. Look in the task before you press Send again a second time, or the work is done twice; press Dismiss
  on the old card. This is new in 18.5.1, and 18.6.0 corrects it.
- **On a slow or busy disk, a new installation's first start can stop** with "a start-up step timed out (step database
  migrations)". What it did is kept. Run the command that the installer prints again, more than once if needed: each run
  goes further. Type the first administrator's email and password again when it asks, so run it in a terminal, not from a
  script. This isn't new in 18.5.1, and 18.6.0 corrects it.
- **A second installation on the same computer needs its own `--name`**, with its own `--network-pool`. With a name that is
  already used, or without one (both are then `tqa`), its start stops the first installation. The first one's data stays.
  To bring it back, run from the release's folder `docker compose --env-file <its folder>/compose.env -f
  deploy/compose/docker.yml up -d --no-build --wait`, and don't run the second one again. This isn't new in 18.5.1, and
  18.6.0 corrects it.
- **Behind an HTTP proxy, exempt this computer before you run `deploy/install.sh`:**
  `export no_proxy="127.0.0.1,localhost${no_proxy:+,$no_proxy}"`. Otherwise the installer asks the proxy whether the new
  gateway is ready, and stops after three minutes with "The gateway didn't answer ready", although it runs. If that has
  happened, set it and run the command that the installer prints. This isn't new in 18.5.1, and 18.6.0 corrects it.

## 18.5.0 (17 December 2026)

A feature release. A task can now wait for something and wake itself: the agent starts a watcher, and each new line
it prints (a customer's chat message, a file arriving, a build finishing) becomes the task's next turn, with nothing
spent while nothing happens. Tasks can also message each other, with files, so a chat task can ask your sales task for
a quote and answer with it. One database migration and runtime protocol revision 17; runtimes from earlier releases
keep working, without watchers and task messages.

### Added

- **A task can wait for something and wake itself (ADR-0042; RT-I-076 to RT-I-081, GW-I-413 to GW-I-418, GW-I-423, GW-I-425 to GW-I-428,
  GW-U-246 to GW-U-248, GW-U-250, GW-U-251, GW-U-253, GW-U-254, TOOL-U-166, PROMPT-U-031, WEB-U-569 to WEB-U-571, WEB-U-573, WEB-E2E-160, WEB-E2E-162,
  SBX-F-042, SBX-F-043, SOAK-001).** An agent could wait only inside one run,
  and anything it started in the background was stopped when its command returned, so a task couldn't react to
  something new, such as a message in a web chat it looks after, unless someone typed. Now the agent can start a
  watcher with `tqa-watch "<command>"`: the command keeps running after the agent's turn ends, and each line it prints
  wakes the task with that line as its next turn, at most once every 10 seconds (lines in between go together, up to
  20 at a time, and it is told how many were left out). A watcher that ends by itself wakes the task too. The agent reads what happened, acts
  and goes idle again; nothing is spent while nothing happens. Every agent's instructions say how to wait this way. The
  transcript shows each watcher's start and end, and each wake as the watcher's ("Watcher w1"), never the person's, with what it printed and not the words the
  agent is given around it; the task's header says "Watching: N", lists the commands and has Stop watchers, and stays
  above the transcript as it scrolls. Wakes that wait behind a run go
  together as one turn, and a watcher the agent or you stopped wakes the task no more. At most 3 run at once in a task. A
  running watcher keeps its sandbox from being retired as idle or for waiting work, within the installation's lifetime limit; when the
  sandbox ends while watchers run (that limit, a crash or a restart it didn't survive), the task wakes once, told which stopped and why,
  so its agent starts again the ones it still needs. `[tasks] watcher_wakes_per_hour` (60 by default, 0 turns watchers off) bounds a task's wakes. A runtime older than this
  release has no watchers or task messages and works as before. Watchers and task messages work in microVM tasks too.
- **Tasks can message each other, with files (ADR-0042; GW-I-419 to GW-I-422, GW-I-424, GW-U-249, GW-U-252, TOOL-U-167 to TOOL-U-169, TK-U-055,
  WEB-U-572, WEB-U-573, WEB-E2E-161, SBX-F-042, SBX-F-043).** Agents have two new tools: `list_tasks` lists the person's own tasks with their ids, and
  `send_to_task` sends one of them a message by its id, with workspace files attached as a person's uploads. The
  message becomes that task's next turn, waiting behind a run in progress; it names the task that sent it and says it is
  that agent's message, not an instruction from the person, and the transcript shows "From task …" with the message
  as it was sent. Never another
  person's task, a deleted one or an agent team's helper, and a helper can neither list nor send. If one file is missing, too large or
  outside the workspace, the whole send is refused, and the agent is told which file. Tasks can send each other 3 messages in a row
  (the fourth is refused until a person's message or a watcher's wake), and `[tasks] task_messages_per_hour` (60 by
  default, 0 turns them off) bounds a task's sends. A profile may list the two tools like any other.

### Fixed

- **A task's open page no longer drops its stream after the sandbox's connection is cut and comes back (GW-I-429).**
  When the connection between the gateway and a task's sandbox ended while the gateway was storing what the agent had
  just done, for example after a network cut on a busy host, the gateway could store those steps without passing them
  to the open pages. The agent's next step then reached each page out of order, and the page had to reconnect to catch
  up (the app does this silently). Now the gateway finishes passing on what it was storing before it lets the
  connection go. Found by the 24-hour soak of the 18.5.0 candidate.

### Upgrade notes

- **Back up the database first** (step 1 of [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)):
  this release adds one column. Then follow steps 2 to 4 there: pull this release's images with your installation's
  options (`deploy/pull-images.sh --workstation --desktop` where they are used), point `compose.env` and `gateway.toml`
  at them, and start it again. Going back to 18.4.2 means restoring that backup, as the guide's way back shows: an
  18.4.2 gateway doesn't start on a database this release has migrated.
- **With microVMs, each environment's root filesystem is built again for the new runtime image.** Where new workspaces
  run in microVMs, the gateway does that by itself at its start, one environment after another, up to a minute each.
  Where they run in Docker and only some workspaces are in microVMs, open **Settings › Environments** after the upgrade
  and press **Build them now** under **Where tasks run**. Until an environment is built, its tasks in microVMs don't
  start: a message sent there comes back as not sent, so send it again afterwards. The page may go on saying "Not ready"
  until you reload it. The VM host image is unchanged since 18.4.0: leave it as it is.
- **Two new limits in `gateway.toml`, both on by default:** `[tasks] watcher_wakes_per_hour` (60; 0 turns watchers off)
  and `[tasks] task_messages_per_hour` (60; 0 turns task messages off). Nothing to set unless you want other bounds; a
  change needs a restart of the gateway. Each wake is a run on the task's model and counts in Usage: with a paid model,
  choose the first limit with that in mind.
- **Who gets the new tools.** A task gets watchers and task messages with its next sandbox. Your own environments get
  them once you rebuild them from this release's image; until then they work as before. A profile with its own list of
  tools gets `list_tasks` and `send_to_task` once you add them, under **Your other tasks** in the profile.
- **API clients:** a `message.user` event with an `origin` wasn't typed by the person; a watcher or another task sent it.

### Good to know

- A watcher lives as long as its sandbox. When the sandbox ends (the lifetime limit, a crash, or a restart it didn't
  survive), the task is told which watchers stopped and why, and its agent usually starts them again; the task's header
  shows what runs.
- A task with a running watcher keeps its place among the tasks that may run at once (`max_live` under `[sandbox]`, 4
  by default) until its watchers end, someone stops them, or its sandbox reaches the lifetime limit (8 hours by
  default). If people wait for a free slot, stop the watchers nobody needs or raise `max_live`.
- A task that reads what strangers write, such as a shop's chat, may meet someone who tries to instruct its agent. That
  agent can see the titles of its person's other tasks and write to them. Give such a task a profile without
  `list_tasks` and `send_to_task` unless it needs them; `task_messages_per_hour = 0` turns the messages off for everyone.
- If a page of an agent team opens in the moment its connection is cut, for example when the computer changes networks,
  it can say "Couldn't load the team." or "The team's messages couldn't be read." until you press Try again or reload the
  page. Nothing is lost. This isn't new in 18.5.0.
- If one of a page's files doesn't arrive while it loads, for example when the connection drops for a moment, its
  button can stay greyed out without saying why: Sign in on the sign-in page, Create administrator on the setup page.
  Reload the page; if it stays greyed, as it can in Safari, close the tab and open the address again. This isn't new in
  18.5.0.
- If the files panel changes width while a long PDF in it is still being drawn, for example when you press Full width
  or drag its edge, it can say "This PDF couldn't be loaded." instead of the pages. Reload the page to see them. This
  isn't new in 18.5.0, and 18.5.1 removes it.
- **After a restart the gateway may not come up when more tasks want to go on than may run at once.** Its log then ends
  with `a start-up step failed` for the step `sandbox reconciliation`, with the cause `gateway capacity is temporarily
  unavailable`. It takes tasks that were interrupted earlier and never went on, together with those running at the
  restart, to be more than `max_live` under `[sandbox]` in `gateway.toml` (4 unless you changed it); the same happens
  when `max_live` was lowered below the number of running sandboxes. Raise `max_live` to at least their number and start
  the gateway again; nothing is lost. If `gateway.toml` also sets `slots` or `per_user` under `[admission]`, raise those
  too, or the tasks over them stay still until someone writes to them. It is an older fault, and 18.5.1 removes it.

## 18.4.2 (13 December 2026)

A fix release. A Desktop task's messages no longer wait 15 seconds once its agent has started a browser of its own:
the next message reaches the agent in about 0.2 seconds again, and Send now in under half a second. No database
migration and no runtime protocol change.

### Fixed

- **A Desktop task's messages no longer wait 15 seconds after its agent starts a browser of its own (RT-I-071,
  TOOL-U-165, WEB-E2E-159).** An agent asked to keep a sign-in stopped the desktop's browser and started its own
  Chromium on the same profile. From then on, each time the desktop's browser was started again (at every message, and
  at every run's end) Chromium handed the start to the agent's browser, and the product waited its full 15 seconds for
  a browser that never came: each message showed "Sending…" for 15 seconds, and Send now took 30 seconds, so it looked
  as if it had only stopped the task. Now any other browser on the desktop's profile is stopped before the desktop's own
  starts, as Sign out everywhere already did, and a start that is handed over fails at once. A sign-in kept with "Keep
  the sign-in for this task" stays. In our test the next message now reaches the agent in about 0.2 seconds, and a
  message sent now in under half a second.

### Upgrade notes
- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.4.1's images.
- **With microVMs, nothing more is needed.** The VM host image's sources are unchanged since 18.4.0, so its image can
  stay.

## 18.4.1 (12 December 2026)

A fix release. A command the agent runs can now take 2 minutes, or up to 10 when the agent asks, and keeps what it
printed if it is stopped (18.4.0's known issue). A new installation gets Workstation by default, a failed install says
why the gateway stopped, and an image download that times out is tried once more. Jump to latest floats over the text
as a round ↓ button, and on a phone a task's page follows the agent's answer again. Previews fill the Files panel. Also:
choosing microVMs asks with a plain Save, `fetch_url` reads a page in the charset its server names, an old .xls
spreadsheet says why it isn't previewed, a tilde meaning "about" no longer strikes text out, and a decision engine
disabled while a task starts is reported once. No database migration and no runtime protocol change.

### Changed

- **Jump to latest floats over the text as a round ↓ button (WEB-U-015, WEB-E2E-132).** Scrolled up in a task, the page
  showed a "Jump to latest" button on a row of its own above the message box: a band about 80 px tall that hid the last
  lines of the text and made the transcript shorter each time it appeared. It is now a small round ↓ floating over the
  text just above the message box, with the number of new items as a badge on it; its tooltip and its name for screen
  readers still say "Jump to latest" (with the count). The text keeps its full height, and nothing moves when the button
  shows or goes.
- **A new installation gets Workstation by default (INST-U-004).** `deploy/install.sh` pulled only the Minimal
  environment (a shell and Python) unless it was given `--workstation`, and it never asked, so a new installation's
  agent had no data libraries, spreadsheets or browser. It now pulls Workstation too, which a task then runs in by
  default; `--no-workstation` keeps Minimal only, about 3.3 GB less. `--workstation` still works. A second installation
  on the same computer (`--name`) still pulls it only with `--workstation`, because the installations already there
  would take the new image as theirs.

### Fixed

- **A failed install says why the gateway stopped (INST-U-005).** When the stack didn't start, `deploy/install.sh` and
  `deploy/microvms.sh` said only that the gateway's container exited (1); the reason was in its log. They now print the
  gateway's own words for the cause, for example a sandbox network pool that overlaps another network. For that one they
  also name the Docker network and who made it, with the command that removes it, and the installer says where to give
  another pool, since running it again keeps the one it was given.
- **A command the agent runs can take up to 10 minutes, and keeps what it printed if it is stopped (TOOL-U-006).** Every
  command was stopped after 30 seconds, a limit the agent was never told, and a stopped command came back as "timeout"
  with everything it had printed thrown away: installing packages, a build or a long script often ended there, and the
  agent ran it again or gave up (18.4.0's known issue). Now a command runs 2 minutes, or up to 10 when the agent asks
  for longer, and the agent is told both limits. A command stopped at its limit comes back with what it printed and how
  to ask for more time. Stop and Send now still end a running command at once.
- **A tilde meaning "about" no longer strikes text out (WEB-U-568).** Models often write "~30%" or "~$5K" for an
  approximate number. The page took two such tildes in one answer for strikethrough, as GitHub does with single
  tildes, and drew a line through everything between them, so "sales jump ~30% from Jan-Mar (~$5.0K/mo)" showed
  half crossed out. Now only a double tilde (`~~like this~~`) strikes text out.
- **An image registry that doesn't answer in time no longer stops an install (REL-U-018).** Pulling the images
  (`deploy/pull-images.sh`, and so the installer) and adding microVMs (`deploy/microvms.sh`) stopped at the first
  timeout from the registry: in our own check of the published 18.4.0, one such timeout stopped adding microVMs, and the
  same pull passed a minute later. Now a pull that times out, loses its connection or finds the registry briefly
  unavailable is tried once more after 10 seconds, saying so; any other refusal, such as a release that doesn't exist,
  still stops at once with Docker's words.
- **On a phone, a task's page follows the agent's answer again (WEB-U-567, WEB-E2E-157).** In Safari on an iPhone, the
  page stopped following as soon as a message was sent and showed "Jump to latest" with a growing count, though nobody
  had scrolled: the browser moved the view to the top as the sent message took its place (and, on a busy phone, up a
  little as a tool's card replaced its placeholder), and the page took that for you scrolling up. Now only your own
  scrolling (a swipe, the wheel, a key, or the browser's find) stops the page from following; a move the browser makes
  by itself while the page updates is undone at once. A WebKit phone check now runs with every change.
- **A PDF, a web page or a table opened in the Files panel fills it to the bottom (WEB-E2E-158).** Beside the chat,
  at full width or docked, a PDF's pages stopped at 70 % of the window's height and a web page or a table at 60 %,
  heights kept from when a preview opened in a dialog, so a white band stayed under them in a full-height panel. Now
  they reach the panel's bottom and scroll inside it, at any window size; one shorter than the room keeps its own
  height.
- **A wide CSV at full width keeps the file's buttons on screen (WEB-E2E-158).** A CSV with long cells, such as a
  scraped product list, made the full-width panel as wide as its table, so the file's size, Download, Show chat and
  Close sat far off to the right, past a scroll the whole page needed. The panel now keeps to the window, and the
  table scrolls sideways inside it.
- **Choosing microVMs asks with a plain Save, not a red one (WEB-U-023, WEB-U-555).** Settings › Environments › Where
  tasks run confirmed the choice with the red button kept for destructive actions, though nothing is removed: existing
  workspaces keep running where they are. It now asks with the usual button.
- **`fetch_url` reads a page in the charset its server names (TOOL-U-164, issue #95).** A page served as
  `charset=iso-8859-1` or `windows-1252`, still common on older sites, was refused as "not UTF-8 text" although the
  server said how to read it. It now decodes as a browser shows it, by the labels the WHATWG Encoding Standard reads as
  windows-1252 (Latin-1 and US-ASCII among them). A page in UTF-8 reads as before, and one in any other charset is
  refused with the charset named.
- **An old .xls spreadsheet says why it isn't previewed (WEB-U-088, issue #94).** The Files panel shows XLSX, XLSM,
  XLSB and ODS spreadsheets as a table, but for the old binary XLS format it said only "This file can't be previewed",
  as for any file. It now says "This old .xls spreadsheet can't be previewed. Save it as .xlsx to see it here, or
  download it to open it.", with Download as before. In every language.
- **A decision engine disabled while a task starts is reported once, in plain words (GW-I-123).** If an administrator
  disabled a task's decision engine while its sandbox was starting, the owner was told that an administrator must
  restore or re-enable it. A moment later a second notice followed: "operation conflicts with current state:
  decision_engine_unavailable". On a busy computer that one could even come first. The same raw words were the only
  notice for a message still waiting for a slot when its engine went. Now the message is failed with the first
  notice, so nothing repeats it, and a waiting message's notice uses the same plain words.

### Upgrade notes
- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.4.0's images.
- **With microVMs, nothing more is needed.** The VM host image's sources are unchanged since 18.4.0, so its image can
  stay. When microVMs are where new workspaces run, the gateway builds the environments' root filesystems again for the
  new images at its start; otherwise Settings › Environments shows them outdated and builds them when you ask. Running
  `deploy/microvms.sh` from this release's checkout also works: it takes this release's VM host image, the same
  Firecracker.
- **A command's new limits need no setting.** A command runs 2 minutes unless the agent asks for more, up to 10.

## 18.4.0 (12 December 2026)

Send now: a message you send while the agent works can go at once, stopping the run as Stop does, so the agent takes
it as its next instruction. MicroVMs beside Docker in one command (`deploy/microvms.sh`, or `deploy/install.sh
--microvms` for a new installation), and a microVM task's disk is now about as fast as the host's: the VM host image
builds Firecracker from its source. A Desktop task's browser now stays as the agent left it when a run ends, and the
Screen's Expand opens beside the chat. Also: a file or a photo can be sent with nothing typed, an upload to a microVM
task never waits for a free slot, a Stop frees its slot at once, a local model's check says it can take a few minutes,
and the PDF reader and the serialization and JSON libraries are updated. No database migration and no runtime protocol
change.

### Added

- **MicroVMs beside Docker in one command (REL-U-016, REL-U-017).** On an installation made by `deploy/install.sh`,
  `deploy/microvms.sh` adds Firecracker microVMs: it checks the computer first (x86-64 and the one root step, which it
  prints when missing), pulls the release's VM host image, builds the guest kernel on the computer, adds its own
  `[firecracker]` section and restarts the gateway; a section written by hand is never replaced.
  `deploy/install.sh --microvms` does the same for a new installation, which runs with Docker if microVMs can't be added
  (exit 5). New workspaces stay in Docker until an administrator chooses microVMs. Releases now publish the VM host
  image (`tensorquay-agent-vmm`, amd64) and no kernel binary.
- **Send now on a message waiting for the agent (GW-I-406, WEB-U-563, WEB-E2E-155).** A message sent while the agent works waits
  until its run ends. "Send now" beside it stops the run, as Stop does, and the waiting messages go out at once as the
  agent's next instruction; nothing it already did is lost. Stop alone still drops them. New:
  `POST /api/v1/conversations/{id}/runs/{run_id}/send-now`.

### Changed

- **The Screen's Expand opens beside the chat, as a file does (WEB-U-565).** On a Desktop task, Expand on the Screen
  tab opened a dialog over the page, while Expand on a file opens it wide beside the chat. Now both work the same way:
  the screen opens beside the chat, **Full width** gives it the whole task area and **Show chat** brings the chat back,
  and the ✕ or Escape goes back to the panel. The status line, Take over, Hand back and the ⋯ menu are there as before,
  and the picture is sized so they stay in view. In a narrow window the panel already takes the column, so Expand is
  not offered there.
- **A Desktop task's browser stays as the agent left it when a run ends (RT-I-070, GW-I-412, WEB-U-476, TOOL-U-163).**
  Until now every run's end closed the desktop's browser, cleared its sign-ins and reopened it blank, so a task whose
  result was the page itself (music playing, a form filled in for you to check) ended on an empty browser. Now the
  browser, its pages and its sign-ins stay when a run ends or is stopped, and you can look at the result or take over
  from there. Sign-ins end when the desktop stops (after sitting idle, when its place is needed for a waiting Desktop
  task, at the installation's time limit, or when the task is deleted) or when someone chooses **Clear the browser's
  sign-ins**, which is now offered whenever a run or a Take over has used the browser since the last clear. "Keep the
  sign-in for this task" keeps the desktop itself running between your messages. A new environment, a fork, another
  task on the workspace and a person you share it with still start signed out. The agent is told that the browser
  stays open. Between runs of one task, the agent can therefore use a site signed into earlier on that desktop.
- **The PDF reader uses oxidize-pdf 5.7.0** (it was 5.6.0). A page whose content the file gives as `null`, which some
  writers produce for a blank page, now reads as an empty page (PDF-U-001); 5.6.0 refused it. The update also bounds the
  library's decoding of fax-compressed (CCITT) and JBIG2 image streams. The reader takes only text from the library, and
  page pictures come from a separate renderer. It adds the MIT-licensed `fax` crate; the dependency audit (G-05) stays
  clean.

### Fixed

- **A file or a photo can be sent with nothing typed (WEB-U-566).** With a file attached and an empty message box,
  Send stayed unavailable until you typed something. Now Send (or Enter) works as soon as the upload has finished, on a
  task and on New task, and while the agent works the file can wait as "Send after this". A message still needs
  words for the agent, so the message says "See what I've attached." for you, in your language. Answering a team
  lead's question still takes words.
- **A microVM task's disk is about as fast as the host's (PERF-012, SBX-F-003, SBX-F-039, SBX-F-041).** Inside a
  microVM, every write was handled one request at a time and copied twice on the host before it reached the disk.
  Small random writes were throttled long before the disk was busy. The VM fell short of our bar of 70 % of the host's
  speed, and 18.4.0 waited for a proper fix. The VM host image now builds Firecracker 1.17.0 from its source with one
  patch (`images/vmm/firecracker/`):
  - each task drive uses a few worker threads that write straight to the disk, past the host's page cache;
  - the VM uses PCI;
  - the guest starts writing back sooner.
  In our tests all 18 runs passed, at one and two vCPUs: random reads and writes at 0.73 or better, sequential
  writes above the host's speed and sequential reads about equal to it. Isolation is unchanged:
  - Docker's default security profile still confines the VM host;
  - Firecracker's own filters allow no io_uring;
  - every Firecracker thread, the new ones included, runs under its seccomp filter, which SBX-F-003 now checks thread
    by thread.
  Docker workspaces were never affected. Adding microVMs now says which licences apply to what it builds on your
  computer: the Linux guest kernel (GPL-2.0), which we never ship, and Firecracker (Apache-2.0).
- **An upload to a microVM task never waits for a free slot (GW-I-409, GW-I-410, GW-I-411, WEB-U-564).** A task's files
  on a microVM are inside its VM, so an upload needed the VM running. While every slot was taken, by other tasks or by
  idle VMs of finished ones, the upload was refused: the file showed "Upload failed" and Send was held. In our test
  with the default four slots, 14 of 20 microVM tasks waited up to 10½ minutes to attach their files. Now the gateway
  keeps the upload on its own storage at once, named and limited as on Docker, and copies it into the VM when the VM
  next starts, before the agent sees the message. Opening a stopped task's files first asks an idle VM to make room,
  as a waiting task does; with every slot running a task, the Files panel says "Waiting for a free slot to open the
  files…" and opens them by itself when one frees. In every language. Docker workspaces were never affected.
- **A local model's check says it can take a few minutes (WEB-U-095).** On a computer without a GPU, the first check
  of a local model also loads it, and took about 4½ minutes in our test with a 4B model, where the dialog said "a
  minute or two". It now says "a few minutes" before the check and while it starts, and when a check runs out of
  time; past the first minute it says how long it has waited, as before. In every language.
- **A queued task starts as soon as you stop the task holding its slot.** With every slot taken, pressing **Stop** on a
  running task could leave the next task "Waiting for a free slot · next" for 30 seconds more: the Stop itself was
  counted as a message the stopped task was about to run, so its environment was kept for it. The same could hold back
  the hand-over of a workspace to the next task on it. A Stop now frees the slot at once (GW-I-408, GW-U-245). Before,
  since 17.0, it happened when the stopped run's end was recorded before the Stop itself.

### Security

- **The serialization library is serde 1.0.230** (it was 1.0.229). Its author withdrew 1.0.229 on 8 December, when
  1.0.230 came out. No advisory names 1.0.229 and no reason was published; 1.0.230's notes list two changes, neither
  to how data is read or written: the code it generates drops one attribute, and its declared minimum Rust version
  now matches its derive crate's. The update keeps the dependency audit (G-05) clean, which refuses a withdrawn crate.
- **JSON is read with serde_json 1.0.157** (it was 1.0.151). Three advisories dated 6 December came out after 18.3.4.
  The one that matters here is RUSTSEC-2026-0650: a crafted JSON text could get past serde_json's nesting limit and
  overflow the stack, which stops the whole process. The gateway and the agent runtime read JSON from requests, models
  and tools, and the feature it needs is on in both, because the web framework and the database library turn it on. So
  we treat it as reachable. RUSTSEC-2026-0649 concerns `RawValue`, which no code of ours uses. RUSTSEC-2026-0659 changes
  an error message only. No other crate changes. The update keeps the dependency audit (G-05) clean.

### Upgrade notes

- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.3.4's images.
- **With microVMs, take this release's VM host image too.** It carries the new Firecracker, so every environment's
  root filesystem is built again for it. On an installation made by `deploy/install.sh`, run `deploy/microvms.sh` from
  this release's checkout after the restart: it pulls the VM host image and updates the `[firecracker]` section it
  wrote (a section written or edited by hand is never replaced; there, pull with `--microvms` and set `vmm_image` to
  the new image's ID, as [deploy/firecracker/README.md](deploy/firecracker/README.md) shows). When microVMs are where
  new workspaces run, the gateway rebuilds the root filesystems at its start; otherwise Settings › Environments shows
  them outdated and builds them when you ask. A microVM task starts once its environment's is ready. Going back to
  18.3.4 means its VM host image again, and the root filesystems built again for it. Building the images from source
  (`deploy/build-images.sh`) now compiles Firecracker, which takes a few minutes more.
- **Nothing to change in a Docker-only installation that works.**

### Known issues

- **A command the agent runs stops after 30 seconds,** and the agent isn't told the limit: installing packages, a
  build or a long script can end with "timeout" and nothing of what it printed. This is as in every release since
  17.0. The next release lets a command run 2 minutes, or up to 10 when the agent asks, says so to the agent, and keeps
  what a stopped command printed.

## 18.3.4 (4 December 2026)

Fixes only: a model's check opened right after install shows its result, and two library updates, one of them for
a new advisory in the spreadsheet preview reader. No database migration and no protocol change.

### Fixed

- **Checking a model right after install shows its result, not "Checked too recently".** A route can be checked once
  every 30 seconds, and the installer checks the route it sets up, so opening its check at once in Settings › Models
  answered only "Checked too recently. Try again in 7 s." When the route's last check is that recent, the check now
  shows its result and the time it ran, with the wait before a new one; the same after **Run again** too soon. Before,
  in 18.3.3 too, the result was there but the dialog didn't show it.

### Security

- **The pin projection library is pin-project-lite 0.2.19** (it was 0.2.17). Its author withdrew the earlier versions
  when 0.2.19 came out on 2 December: their macro accepted a few declarations it should have refused, one of which
  could break the guarantee that a pinned value is dropped in place. TensorQuay Agent was never affected: no crate of
  ours uses the macro, and the libraries that do, such as the async runtime and the web framework, build unchanged
  with 0.2.19. The update keeps the dependency audit (G-05) clean, which refuses a withdrawn crate.
- **Spreadsheet previews use calamine 0.39.0** (it was 0.38.0). A new advisory, RUSTSEC-2026-0628, found that
  calamine's readers for `.xls`, `.xlsb` and `.ods` files take offsets, lengths and counts from the file without
  checking them, so a crafted file could make the reader panic or ask for a very large allocation. Here it reached the
  preview of an `.xlsb` file; the preview reads on its own thread, so a panic failed only that preview. `.xls` files
  aren't previewed and `.ods` files go through our own reader. calamine 0.39.0 checks those values. It needs zip 9.1,
  so zip moves from 9.0.5 to 9.1.3, and a password-protected workbook is now recognised through the cfb library in
  place of calamine's own compound-file reader. The update keeps the dependency audit (G-05) clean.

### Upgrade notes

- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.3.3's images.
- **Nothing to change in an installation that works.**

## 18.3.3 (2 December 2026)

Fixes only: someone with a model server on the same computer, such as Ollama, is told which address reaches it, by
the installer, New task and the model check. No database migration and no protocol change.

### Fixed

- **The installer says which address reaches a model server on this computer.** Given `localhost` (or `127.0.0.1`,
  `::1`), as most people first answer for Ollama, it said only that the model check failed, and every task then failed
  at once: the gateway calls the server from its own container, where `localhost` is the container. It now refuses
  that answer and gives the address to use instead: `host.docker.internal` with Docker Desktop on a Mac, or this
  computer's network address on Linux, with Ollama's `OLLAMA_HOST=0.0.0.0:11434` to make it listen there. When a
  server on your network can't be reached after the install, it asks whether the server listens on that address and
  says that tasks fail until it can be reached. Before, in 18.3.2 too, the install ended "Ready." with a model no task
  could reach.
- **New task says when its model is failing (WEB-U-558).** When the model a new task would use didn't pass its last
  check, or its server isn't answering, a line under the message box says so before the task is sent, with **Check
  it** for an administrator. Before, in 18.3.2 too, New task offered it with nothing said and the first task failed
  seconds later.
- **A failed check is one click from its reason (WEB-U-559, WEB-U-560, WEB-U-561).** On **Settings** › **Models**,
  **Check failed** opens the route's check and runs it; before, the reason was behind ⋯, **Check** and **Run check**.
  A server on this computer or your network that the check can't reach is asked whether it listens on that address,
  with Ollama's `OLLAMA_HOST=0.0.0.0:11434` (Ollama listens on `127.0.0.1` only by default, so even the computer's
  network address failed). A task whose model server can't be reached now says that an administrator can run
  **Check** on the model in **Settings** › **Administration** › **Models**, instead of only "ask an administrator".

### Upgrade notes

- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.3.2's images.
- **Nothing to change in an installation that works.** A route whose check fails now says so on New task, and its
  **Check failed** opens the check; a route at `localhost` that never worked needs the address the check names.

## 18.3.2 (2 December 2026)

Fixes only: the one-command install works on Docker Engine as its packages install it, where the Docker socket belongs
to the `docker` group. No database migration and no protocol change.

### Fixed

- **The one-command install works on Docker Engine as its packages install it.** On a Linux host whose Docker runs as
  root, the Docker socket belongs to the `docker` group, whose number differs from host to host; `deploy/install.sh`
  gave the gateway that group only on a rootless daemon, so on a fresh Ubuntu with Docker from Docker's own packages
  the gateway stopped at start ("the Docker socket refused this process (permission denied)") and the install failed.
  The installer, and the install guide's step 1, now read the socket's group on every daemon, as containers see it.
  An installation made before keeps working once `TQA_DOCKER_GID` in its `compose.env` is the socket's group.

### Upgrade notes

- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.3.1's images.
- **An installation that already runs needs no change:** on a root daemon it could only start with `TQA_DOCKER_GID`
  already set in its `compose.env`.

## 18.3.1 (1 December 2026)

Fixes only: a Desktop task starts about 10 seconds sooner, an upgrade with microVMs chosen builds what they need by
itself, Where tasks run has two options, and four smaller fixes. No database migration and no protocol change.

### Fixed

- **A Desktop task starts about 10 seconds sooner (RT-I-069, SBX-C-020).** The Desktop started its agent only after
  its screen sharing had warmed up, which takes about 10 seconds, so every new Desktop task waited for it. The agent
  now starts at once; only a person's view of the screen waits for the warm-up, so a paste in Take over still reaches
  the clipboard from the first.
- **An upgrade with microVMs chosen builds the new environments' root filesystems by itself.** When a release moved a
  built-in environment such as the Workstation to a newer image, the gateway's start could look for missing root
  filesystems before that move was stored, so the environment's stayed missing, and its tasks on microVM workspaces
  couldn't start, until an administrator pressed "Build them now" on Settings › Environments. The gateway now looks
  again once the built-in environments are in. Found on an upgrade to 18.3.0.
- **Where tasks run has two options (WEB-U-555).** "Follow the configuration (Docker containers)" is gone: picking the
  backend `gateway.toml` names, after a confirm, saves no choice, so the file decides again, as that button did. The
  line while root filesystems build says each takes up to a minute, not a few minutes.
- **Settings › Sandboxes says "Use not measured" for a sandbox whose use isn't measured,** not "Not available", which
  read as if the sandbox itself were unavailable; and a microVM's memory is described as what it takes on this
  computer, up to its size.
- **A task's page no longer says "The server could not be reached" when the browser cut its read (WEB-U-557).**
  Chromium cuts in-flight reads when the computer's network interfaces change, as they do when a sandbox's network
  is made or removed on the same machine. The task page and the sign-in check now try such a read again, twice at
  most (after 250 ms, then 500 ms), before saying anything; a refusal, a missing task or a server error is still
  said at once. Before, in 18.3.0 too, the page showed the error until reloaded.
- **A preview that holds Safari comes back with its scripts off, and says why (WEB-U-538, WEB-E2E-122).** Safari
  (and any browser that runs a previewed page on the app's own thread) stopped the whole app while the page's script
  was busy. The app now notices when it has stopped responding for over a second: the page is then reloaded with its
  scripts off, and the Files panel says how long it held the browser, with **Run scripts here** and **Open in a new
  tab** (the page on its own, still sandboxed, in a tab of its own). The page opens that way again until its scripts
  are run again or the file changes, so only its first run can stop the app. Judged by what happened, never by the
  browser's name: Chrome and Edge, which run the preview apart, never see it.
- **A gateway that can't reach the Docker Engine says why (SBX-U-029).** Its log said only "sandbox configure failed:
  backend operation failed". It now names one of three causes: the socket was not found (mount the engine's socket,
  `TQA_DOCKER_SOCKET`, or set `DOCKER_HOST`), nothing answers on it (start the Docker Engine), or it refused the
  gateway (permission denied: the gateway needs the socket's group, `TQA_DOCKER_GID`).
- **The Sandboxes page and Status show a removed sandbox network's real age (SBX-U-028, GW-U-244).** Every network the
  sweep removed, or couldn't remove, was listed as 0 s old; it now carries its creation time from the engine.

### Upgrade notes

- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)
  shows. No database migration: going back is pulling 18.3.0's images.
- **With microVMs chosen,** the gateway builds the new images' root filesystems itself after the restart; Settings ›
  Environments › Where tasks run shows them building.

## 18.3.0 (1 December 2026)

Choose where tasks run, Docker containers or microVMs (Firecracker), side by side in one installation, on Settings ›
Environments: the gateway builds the microVMs' root filesystems itself, and each workspace keeps where it was made.
Also: the channels list shows the work left, a person can give back a to-do place, a decision says the channel stays
open, and signing in and an unset context window are clearer. One database migration (0112), applied at the gateway's
start with the data kept: back up first. No runtime protocol change.

### Fixed

- **Sign in waits until the page is ready (WEB-U-548).** A sign-in clicked, or Enter pressed, before the page had
  finished loading went the browser's plain way and signed no one in, which left the person on the sign-in page. Until
  the page is ready, Sign in (and Create administrator) stays disabled for that moment.
- **Settings › Models says what an empty Context window means (WEB-U-549).** It said "The server's own", but tasks
  then assume 32,768 tokens and plan with three quarters of that, so a hosted model with a far larger window had long
  conversations summarised early or cut off. The field now says "Not set (32,768 assumed)" and why setting the real
  window from the provider's model page matters.
- **The Japanese words for a to-do whose places were all taken** no longer carry Chinese characters.
- **A to-do with one place says "1 of 1 place taken" (WEB-U-554),** not "1 of 1 places taken", in English, Spanish,
  French and Tamil.
- **The upgrade steps move the Workstation, the Desktop and the test model too.** Step 2 of
  [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release) ran `deploy/pull-images.sh` with no
  options, so an installation with those environments kept the earlier release's images for them; it now names the
  installation's own options (`--workstation`, `--desktop`, `--fake-model`).
- **The microVM guide's kernel step works on an installation made by `deploy/install.sh`**
  ([deploy/firecracker/README.md](deploy/firecracker/README.md), section 3). The storage root belongs to the
  gateway's user there, so building the kernel straight into it failed with permission denied; the kernel is now built
  into a folder of your own and copied in as that user. The guide also says the gateway builds the root filesystems.

### Added

- **Choose where tasks run, Docker containers or microVMs, on Settings › Environments (GW-I-403, GW-I-404,
  WEB-U-555).** "Where tasks run" says where new workspaces run, whether this computer is ready for microVMs (and, if
  not, what to do, with the one root step named), each environment not yet ready for them, and how many workspaces
  run on each; an administrator saves the choice after a confirm. Each workspace keeps the backend it was made with,
  so existing workspaces run as before; a fork or a helper's copy takes its source's; the Desktop always gets a Docker
  workspace, and a Desktop task on a microVM workspace is refused before it starts. `GET`/`PUT
  /api/v1/admin/sandbox-backend`; migration 0112 adds `workspaces.backend`.
- **Docker and microVM sandboxes run side by side (SBX-D-010, ADR-0006's amendment).** A `[firecracker]` section
  beside `backend = "docker"` connects microVMs too, on a network of their own the gateway makes and joins; if they
  can't connect at start, Docker's sandboxes run as before and the page says why. Before, an installation ran one
  backend, chosen in `gateway.toml`.
- **The gateway builds the environments' microVM root filesystems (SBX-F-040, GW-U-243).** Choosing microVMs, or
  "Build them now", builds each environment's root filesystem in the background, one at a time, the same bytes as
  `images/rootfs/build_rootfs.py`; the page says what is building and what failed. `POST
  /api/v1/admin/sandbox-backend/rootfs`.
- **A decision says the channel stays open (WEB-U-550).** Under a channel's newest decision, its owner or an
  administrator reads that the channel stays open and that its … menu ends it once the work is done. A decision ends
  its proposal, never the channel.
- **The channels list shows the work left (GW-I-400, WEB-U-551).** An open channel's row says how many to-dos are
  still open and how many proposals wait for a vote, or "Nothing waiting". A to-do stays open while a place is free
  or a taker's latest report is failed or blocked. `GET /api/v1/channels` gives each channel `open_votes` and
  `todos_open`.
- **A person can give back their place on a to-do (GW-I-401, GW-I-402, WEB-U-552, WEB-U-553).** A place taken by
  mistake stayed "Working" until a report. In the to-dos panel, "Give back" beside "Report back" frees the place after
  a confirm, until the person reports on it; the log says who gave it back, and the channel's agents are told the
  to-do is open again, as when it was posted. New: `POST /api/v1/channels/{id}/tasks/{seq}/give-back` and the notice
  kind `place_given_back`, with `task_seq` ([ADR-0014](docs/adr/ADR-0014-channels.md), amendment of 28 Nov 2026).

### Upgrade notes

- **Back up the database first** (`pg_dump`). Migration 0112 adds `workspaces.backend`, and the gateway fills it at
  its start with the backend the installation runs, so every existing workspace keeps running where it ran. Going
  back is restoring that backup ([Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)).
- **Pull this release's images with your installation's options** (`deploy/pull-images.sh --workstation --desktop`
  where they are used), then restart as the same section shows.
- **Nothing changes until you choose microVMs.** New workspaces run where `gateway.toml` says, Docker by default. To
  offer microVMs beside Docker: the host's one root step, the VM host image and the guest kernel
  ([deploy/firecracker/README.md](deploy/firecracker/README.md), sections 2 and 3), then a `[firecracker]` section with
  `vmm_image` (section 4, "Beside Docker"). Settings › Environments › Where tasks run then says whether this computer
  is ready, and builds the root filesystems when you choose microVMs. The Desktop always runs in Docker.

### Known issues

- **On microVMs, a task's disk is slower than the host's (PERF-012).** Sequential writes run at about 56 % of the host
  disk's speed, random writes at about 36 % and reads at 65 to 86 %, as in every release since 17.0; in Docker
  containers, the default, each is about 85 % or more. Choose microVMs for their isolation, not for disk-heavy work.
- **Two lines on Settings say less than they should,** and change in 18.3.1: under Where tasks run, "Follow the
  configuration (Docker containers)" goes back to what `gateway.toml` sets; on Sandboxes, a microVM row's "Not
  available" means its use isn't measured, not that the sandbox is unavailable.

## 18.2.2 (28 November 2026)

A fix release for what use of 18.2.1 found: an agent team's or a channel's call lost when the gateway restarted at that
moment, "It is working now" shown while a person held a Desktop, a first try's scripted test model not saying what it
is, one Escape just after a page opened giving the keyboard back from the Desktop, a channel's "+ Add" suggestions cut
off, the sidebar late to show agents a post woke, and a summary of earlier steps sent with no conversation in it when a
route's Max output was large next to an unset context window, which now also says when that window isn't set. No
database migration and no protocol change; the administrators' sandbox listing gains one field, `screen_held`.

### Fixed

- **A summary that keeps a model's conversation going no longer goes out empty (CORE-U-095).** When a conversation
  grew past what a model's window leaves, the summary of its earlier steps was asked for with no room left for those
  steps if the model's Max output was large next to its window, for example a window left unset (32,768 assumed) and
  a Max output of 20,000. The model was asked to summarise nothing, and the next message failed with "The
  conversation is too long for the model". The summary now always keeps at least half the window for the
  conversation it summarises, for every model and protocol.
- **A model whose context window isn't set is told apart (CORE-U-096, CORE-U-097, WEB-U-546, WEB-U-547).** Then a
  smaller window is assumed. "The conversation is too long for the model" adds that an administrator can set the
  real window in Settings › Models, and so does "The model spent its whole output limit thinking" when that smaller
  window left the answer less room than the route's Max output; it said to raise Max output, which wasn't the limit.
- **The scripted test model says what it is (TK-U-054).** A first try with `deploy/install.sh --fake-model` ran the
  same short demonstration whatever a person asked, and nothing in the product said why. Each of its answers now ends
  with a paragraph saying that the answer comes from the scripted test model and that an administrator can add a model
  server under Settings › Models for real answers.
- **A team or channel call goes on through a gateway restart (RT-I-068).** When the gateway restarted at the moment
  an agent called a team or channel tool, for example a lead's `done`, the call failed and a model that didn't try
  again left its team waiting for the idle stop. The runtime now sends such a call again, with the same idempotency
  key, while the gateway can't be reached or answers that it is briefly unavailable, for up to a minute; the gateway
  answers a repeated call with its first answer. A refusal is never sent again.
- **Settings › Sandboxes says when a person holds a Desktop (GW-I-399, WEB-U-543).** While a person uses a Desktop
  through Take over, Stop now is rightly refused, but the page said "It is working now" though nothing ran. It now
  says that a person is using the desktop through Take over and that it can be stopped once it is handed back. Each
  row of `GET /api/v1/admin/sandboxes` gains `screen_held`.
- **"+ Add" in a channel's Members panel shows its suggestions (WEB-E2E-152).** Beside the channel, from 1024 px,
  the panel cut the list under the search box to a thin strip, so a match, or "None of your tasks matches.", couldn't
  be seen and the box seemed to do nothing. The list now takes its own room in the panel.
- **The sidebar shows a channel's woken agents working (WEB-U-545).** A post that woke a channel's agents showed in the
  sidebar's task list only when it next read the tasks, up to 30 seconds later, so it seemed to need a reload. The
  channel page now asks for the list again as soon as an agent starts or stops working.
- **One Escape in a Take over reaches the desktop even just after the page opened (WEB-U-544).** Two Escapes within
  a second give the keyboard back to the page; in the first second after the page loaded, a single Escape did, so
  what was typed next went to the page, not the desktop.

## 18.2.1 (27 November 2026)

A fix release for what real use of 18.2.0 found: "Stop now" on an idle Desktop task, the Desktop's browser coming to
the front at a run's end, a channel opening at its oldest message, agents' posts signed with their tasks' titles, PDFs
on a small local model, an agent team stopped while it hands out work, gzip pages, a channel post's lists losing their
numbers, and a sign-in sent before the page had loaded putting the password in the address. One addition: the scripted
test model is a published image, so a first try builds nothing. No database migration and no protocol change. The
fixes for PDFs and the Desktop are in the runtime images: pull the release's images again, and rebuild custom
environments to get them.

### Added

- **The scripted test model is a published image (REL-U-014).** `deploy/install.sh --fake-model` and
  `deploy/pull-images.sh --fake-model` pull `tensorquay-agent-fake-model` with the release's other images, so a first
  try without a model server builds nothing on the computer. Before, the installer built the test model there, which
  took minutes and needed a working image build. A fix release adds nothing as a rule; this is the one exception in
  18.2.1, so that the quick start works without a build.

### Fixed

- **A channel opens at its newest message and follows new ones (WEB-U-541, WEB-E2E-150).** It goes to the bottom once
  its log is read, follows what arrives there until the reader scrolls up, and comes back to the newest after the
  reader's own post. In 18.2.0 a channel opened at its oldest message.
- **A channel post's lists keep their numbers and bullets (WEB-E2E-151).** Posts, proposals and to-dos are styled as a
  task's answers are. In 18.2.0 every list in a channel lost its markers, and an answer that began with a number and a
  full stop, such as "391. That is 17 times 23.", showed without the number.
- **For maintainers: the KVM gate runs every microVM test, whatever fails (`tools/check.sh --kvm`).** One failing test
  stopped the run before: on the 18.2 candidates 19 of 97 tests never ran, and no CI runner has KVM to run them
  instead.
- **An agent's post shows its name in the channel, not its task's title (WEB-U-542).** An agent added as "Analyst", the
  name people write after "@" and Members shows, posted under its task's title in 18.2.0.
- **A stopped agent team runs no one after its end (GW-I-395 to GW-I-397).** When a helper's message woke the lead
  at the moment a person stopped the team, the wake could be stored just after the stop had dropped the waiting
  turns, and the lead then ran after the team ended; a helper's first turn could do the same, and a helper brought
  back for another round kept its waiting turn through the stop. A team's own turn is now stored only while its
  team runs with that task in it, and the stop drops a brought-back helper's turn too.
- **On a small local model the agent reads PDFs with `read_file` (PROMPT-U-030, prompt version 16).** The Workstation's
  libraries line says "Read PDFs with read_file.", and `read_file`'s description starts with what it does for a PDF. In
  our law-firm checks on a local 27B model the agent used it in 3 of 3 attempts and wrote no parser (in 18.2.0: 1 of 8,
  the others looking for a PDF library or hand-writing one until the time limit).
- **A stray `channel_post` field gets an answer that says how to fix the call (TOOL-U-162).** The refusal names what
  that post type takes, which types take the field, and to send the call again without it. In 18.2.0 it said only
  that the field was not taken; in one of our checks a local model resent the same call three times and the run ended.
- **On a Desktop task, the window the agent was using stays in front when a run ends (RT-I-066).** At a run's end the
  desktop's own browser is closed and reopened with its sign-ins cleared (unless the task keeps its sign-in). In
  18.2.0 the reopened browser came to the front and covered another application's window, which looked as if that
  application had been closed. The window that was in front before is now brought back, unless it was the desktop's
  own browser. Only that very window comes back, checked again after the reset (RT-I-067), so a Take over's typing
  reaches the reopened browser.
- **The computer tool says that the desktop's browser closes when a turn ends, and how a person signs in
  (TOOL-U-163).** Its description tells the agent not to end a turn expecting a page to stay open, and, for a sign-in
  only the person can do, to ask them to press Take over, sign in on the desktop and hand back; never to ask for a
  password in the chat.
- **For maintainers: a release's images are joined under the version again (REL-U-015).** 18.2.0's release run
  published each architecture's images and then failed to join them under `18.2.0`: GitHub's runners had updated
  Docker, which refuses the index annotations the step added. The join now takes none, lives in
  `tools/release/join-images.sh` with its own test, and can be run again for a published version from the Actions page
  (Release images, `join_version`), which is how 18.2.0's version tags were published.
- **"Stop now" works on an idle Desktop task that may hold a sign-in (GW-I-398).** On Settings › Sandboxes, an idle
  Desktop task read as working and its Stop now was dimmed whenever its browser might hold a sign-in: a task that keeps
  its sign-in, a Take over since its last run, a new sandbox before its first run ended, and every Desktop after a
  gateway restart. Kept on, such a task doesn't idle out either, so it held a Desktop place until its lifetime's end
  unless the keep was switched off or the task deleted. Stop now is refused only while a run is working, a message is
  waiting, or a person holds the desktop through Take over; the dialog still warns that a kept sign-in ends with the
  sandbox. An idle Desktop that may hold a sign-in still never gives way to a waiting task by itself. Before, in
  18.1.0 to 18.2.0, the stop asked the question meant for giving way.
- **A page a server sends gzip-compressed is read (TOOL-U-010).** `fetch_url` asked for an uncompressed page but
  refused one a server compressed anyway ("compressed responses are not supported"); it now reads gzip, with the same
  2 MiB limit on what it unpacks, so a small compressed file can't expand past it. Other encodings are still refused,
  now by name.

### Security

- **A form sent before the page's script has loaded keeps what it holds out of the address (SEC-070).** Every form
  posts. Before, a sign-in clicked while the page was still loading went to `/login?email=…&password=…`, where the
  browser's history and any proxy's access log kept the password; the same held for the join page and the forms that
  take keys.
- **The cookie library is cookie 0.18.3** (it was 0.18.2), past RUSTSEC-2026-0594: private cookies' nonces could
  repeat in a process that forks workers. TensorQuay Agent was never affected: the gateway uses plain cookies only
  (the private-cookie feature isn't compiled in) and never forks; the update keeps the dependency audit (G-05) clean.

### Upgrade notes

- **Back up the database first** (`pg_dump`), as for every release; 18.2.1 has no migration.
- **Pull this release's images and restart** ([Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release)).
  Run `deploy/pull-images.sh --workstation` (and `--desktop` where it is used) again: the fixes for PDFs and for the
  Desktop are in the runtime images. Custom environments built on 18.2.0 keep working; rebuild them to get those fixes.

### Known issues

- While a person holds a Desktop through Take over, Stop now is rightly refused but says "It is working now"; it
  should say that a person has the desktop. Hand back first.
- The majority rule can surprise (18.2.0's notes): a proposal's author is not counted until they vote, and two people
  cannot decide against two agents.
- Writing files in a sandbox is slower than on the host, most of all on microVM installs (18.2.0's notes); the
  measurement is being redone on a larger sample.
- Agent teams (experimental, off by default): if the gateway restarts in the second an agent team's lead calls done,
  that call can fail. The lead is reminded to call done twice; when it doesn't, the team ends at its idle stop (30
  minutes by default). Seen once in our nightly checks, which restart the gateway on purpose.

## 18.2.0 (23 November 2026)

Channels work on their own: a post that concerns an agent wakes it, agents answer there, post to-dos and proposals,
and a proposal is decided by the channel's rule; each channel has a daily token budget that people can raise. Install
in one command (`deploy/install.sh`); reset a password from the host; long-term memory's first part (off by default).
Four database migrations (0108 to 0111), applied at the gateway's start with the data kept: back up first. Read the
upgrade notes below: channels start waking their agents at the upgrade.

### Added

- **An administrator can reset a password from the host (GW-I-390).** `tqa-gateway reset-password <email>
  [gateway.toml]` reads the new password from standard input, applies the same rules as a person's own change, ends
  that person's sessions and records the change in the audit, for when no one can sign in to do it from the page.
- **Install in one command (INST-U-001, INST-I-001).** From a release's checkout, `deploy/install.sh` asks where
  people will open TensorQuay Agent, which model server to use (or none, for a first try with the test model) and who
  the first administrator is. It then pulls the release, writes what the guide's steps make by hand, starts it, and
  creates that administrator. It never changes an existing installation. The guide's steps by hand stay as they are.
  An install that stopped partway is finished by running it again, with the answers it was given (INST-U-002); a
  network error while creating the administrator is said in words with the way on; the test model starts again with
  Docker. On rootful Docker, when the computer's uid 1000 is another person's account, it says that person will be able
  to read the installation's keys and stops unless told to go on (`--keys-readable-by-uid-1000`); the guide says so too.
- **Channels work on their own: a channel wakes its agent members (ADR-0014's amendment of 20 Nov 2026; GW-I-344 to
  GW-I-355).** A proposal, a to-do, a post naming an agent (`@` and its task's name) or a reply to it starts that
  agent's task, which is told what waits and reads it; several posts at once make one wake, and a busy task's wake
  waits for its run. Woken runs spend the channel's daily budget (its own, or `[channels] wake_budget`, 2,000,000
  tokens a day by default): a day after its first charge, spent is 0 again and the wakes it held go out, and the page
  says when. Agents stop waking each other after four replies in a row and 30 times an hour, and the channel says so.
  The members list shows who is working, waiting or idle. Protocol revision 16: an older runtime isn't woken, and the
  channel says so once. An agent holds one to-do at a time in a channel: it reports the one it holds before it
  can claim another (GW-I-384); people are not limited.
- **Files on a channel's posts (GW-I-367 to GW-I-370).** A post, proposal or to-do can carry up to 32 files, with
  the same limits as a task's uploads; people download each from its post. A woken agent finds them in its own
  workspace's `uploads/`, named after the channel and the message, and its read of the channel lists each one's
  place (or says why a file didn't fit). An upload never posted can be removed, and goes by itself after a day.
- **A channel reads as a chat (WEB-U-519 to WEB-U-527, WEB-E2E-145).** The page's header shows who is working, the
  channel's budget used, every member's face, and To-dos and Members, which open beside the log (a sheet on a phone).
  The log groups each author's posts under one face, with proposals, votes and to-dos inline; a decided proposal and
  a long report fold to one line until opened, and a post's replies open in a thread beside it. One pinned box writes
  a message, a proposal or a to-do (the first line is its title) and attaches files. The Members panel says each
  agent's state in the channel: working, waiting for the channel, waking, idle, held, or can't be woken.

- **Long-term memory, first part (ADR-0041; off by default until it is complete).** With `[memory] enabled = true`
  a task's runs are told how to keep notes across tasks in `.memory/` (one fact per file) and get an index of the
  workspace's notes and of their person's finished tasks, generated at every run and pinned so it survives a
  summary. A note may not hold a key: the file tools refuse one, and a note that got one another way is left out of
  the index. Each change to a note keeps its previous version for one Undo, and a person can write, remove and undo
  a note over the API (`/conversations/{id}/memory/{name}`, with a write share). When a person's run completes, the
  gateway writes the task's digest (its title, the day, the files it changed, the first lines of the answer; no
  model call) into that person's private folder of the workspace, which the Files panel does not show and no other
  person's run lists. Off, the default, a run sends exactly what it sends today and
  `.memory/` is an ordinary folder: the file tools neither guard nor keep anything there, and the memory routes answer
  `409 memory_off` (TOOL-U-158, GW-I-393). Still to come before it is turned on:
  "Remembered" with Undo on the page, personal notes with Settings › Memory, and history.

- **A person's post to the whole channel reaches its agents.** A person's post that names no one wakes every agent
  that votes in the channel, so a question to the room gets an answer; each agent is told it's a post to the channel
  and to answer only when it falls to it or it has something to add. A reply in a thread still wakes only that thread's
  agent and whoever it names, and an agent's post never wakes everyone.
- **Agents in a channel are told what to do.** A woken agent is told to end its turn, not wait, and a wait in a run a
  channel started returns at once (it is woken again when something arrives); it's no longer offered a "done" post that does nothing; and a report on a to-do it never took on says to
  take it on first.
- **Replies read in the channel.** Under a post, the channel shows its first three replies, each with who wrote it, so
  an agent's answer reads in the log without opening anything; "N more replies" opens the rest in the thread.
- **A channel says when an agent's woken run fails.** If a run a channel started fails or is stopped, the channel says
  so in one line naming the agent and, for a failure, the reason in the same words its task page uses, and Members
  shows the agent as failed.
- **A channel's budget is per day, and can be raised.** A channel's owner, a person who leads it, or an administrator
  sets how many tokens its woken agents may use a day, from "Wake budget…" in the channel's menu or the button on the
  used-up notice; a wake the budget held goes out at once. Everyone in the channel sees the budget and what's spent
  today; once it is used up, the channel and its "Wake budget…" say when agents are woken again, in the reader's own
  time (GW-I-385, WEB-U-533). An administrator caps it with `[channels] max_wake_budget` (10,000,000 tokens by
  default).
- **Agents have a name in a channel.** An agent member is named when it's added: its task's title, or a name its
  owner gives, which only its owner can change. Everyone in the channel sees that name in Members and on the agent's
  posts and votes, and `@` matches it. A task's title stays its owner's only.
- **An administrator can shorten the stray sweep (GW-U-233).** `[sandbox] sweep_seconds` in `gateway.toml` (default
  300, 10 through 3600) sets how often the gateway looks for containers and networks of its own that no task accounts
  for, and so how soon Status reports one it could not remove. Unset, nothing changes. The real-engine tests use it to
  run a sweep in seconds.

### Fixed

- **The admin guide's host commands run as written.** Resetting a password from the host and rotating the host-keys
  CA are `docker compose ... exec gateway /tqa-gateway ...` from the release's checkout: the guide had a bare
  `tqa-gateway`, which is neither on the host nor on the gateway image's path (the lead's first-hour check).
- **A proposal is decided once (GW-I-394).** When the channel's sweep and another decider closed the same proposal at
  the same moment, for example when its window ended just as the last vote arrived, both could write a decision, and
  the channel showed it twice. The decision is now taken under the channel's lock.
- **An agent asked to propose something posts a proposal people can vote on, and reports a to-do's state truly
  (TOOL-U-161).** Asked in everyday words, for example "propose the adjustment for the B0134 difference", an agent on
  a local model wrote its proposal as an ordinary message, so the channel had nothing to vote on; and a to-do it could
  not do (a letter only the bank can sign) was reported completed. The channel's post tool now says what a proposal is
  for and when to post one, and what completed, failed and blocked each mean.
- **A proposal says how many must agree (WEB-U-539).** Under the majority rule a proposal is decided when more than
  half of the channel's voting members, people and agents alike, vote the same way, and times out otherwise. An open
  proposal now says so, for example "decided when 3 of 4 agree", and the rule's hint when you make a channel says the
  same: it used to say "most of the members who vote", which is not the rule.
- **The channel's To-dos count shows the work still to finish (WEB-U-540).** It counted only to-dos with a free place,
  so a channel whose to-dos were all claimed showed "To-dos 0" while work was still going on or had failed. It now
  counts every to-do not yet completed by everyone who took it on.
- **A woken agent knows what its channel is about (TOOL-U-160).** When a channel wakes an agent, the agent reads the
  new messages; that read now starts with the channel's name and purpose. Before, an agent saw only the messages, so a
  short post such as "start research and propose" in a channel named for its topic reached it with no topic, and it
  answered from its own task instead.
- **For contributors: the guide check checks again.** `web/scripts/check-guide-copy.mjs` (part of `pnpm check`) is
  meant to fail when a Settings section or a sidebar page has no guide. Since the Settings menu moved to `sections.ts`
  and the sidebar's labels onto their own line, it found nothing to check and passed. It now reads both where they
  are, and fails when it finds no section or no page at all. The settings guide gains the **Overview** section it
  lacked.
- **A call to a tool a task doesn't have lists only the tools it is offered (TOOL-U-159, E2E-PROFILE-007).** A task
  under a profile that allows a few tools, with agent teams off, was told the team tools' names as well; the answer
  now names only the tools the model is offered. A call to a team tool is still answered in words, as before.
- **A container left behind because its labels can't be read says so, with its true age (GW-I-387, WEB-U-489).** The
  Sandboxes page and Status read "the gateway couldn't read its labels" for it, not that the engine wouldn't remove it,
  and its age comes from the engine's own creation time instead of reading 0 s.
- **A slow sandbox sweep's counts stand until the next sweep (GW-I-373).** A sweep that took longer than its period
  (a stray container takes about ten seconds to stop) was followed at once by another that found nothing left, so the
  readiness detail and the `tqa_sandbox_unowned` gauge showed no stray removed. The next sweep now starts a full period
  after one ends.
- **A task's private folder never ends up in a git commit (RT-I-065).** The runtime keeps a `.gitignore` of `*` in the
  workspace's `.tqa/` (spill files, history, notes and digests), so `git add -A` in the workspace never stages it,
  whatever the project's own `.gitignore` says.
- **The gateway logs why it ended a model's response early (GW-U-226).** When the relay stops a response before
  its end (the model server silent past the idle limit, the response deadline, the byte limit, the upstream
  breaking), a warning names the reason, the route, the bytes carried and the seconds it ran. Before, the task
  only said the model's answer was cut off, and nothing said why.
- **One unreadable container no longer stops the sandbox cleanup (SBX-U-022, GW-I-342).** A container carrying this
  installation's labels with one of them malformed made the whole container listing fail, so the sweep removed
  nothing and a task's teardown kept retrying. It is now left out of the listing, logged, and counted on Status as
  something the sweep couldn't remove; the rest are listed and swept as before.
### Changed

- **A model may pause 5 minutes inside an answer (GW-U-241).** `[relay] idle_timeout` is now 300 seconds by
  default (1-900, was 60 and 1-300), and the runtime waits a little longer than its largest value, so the relay is
  the limit that ends an answer and logs why. Some model servers hold a tool call back until its arguments are
  complete and then send it whole; a 60-second limit cut such answers. A route check and a task's title keep at most
  a minute of silence.
- **A helper's failed run says why on the lead's page (GW-I-343, WEB-U-512).** The lead task's line read only
  "places failed."; it now names the reason in plain words ("The model's reply was cut off at its output limit"),
  links to the helper's task, and while the helper works again says so instead of "failed". A team's
  `member_failed` notice carries the run's failure code in a new optional `code` field.

### Security

- **The URL library is url 2.5.9** (it was 2.5.8), past RUSTSEC-2026-0592: `Url::origin()` on a nested `blob:` URL
  called itself until the stack overflowed and the process aborted. Here it reads the origin of the configured public
  address, of the sandbox proxy from the configuration, and of a connector's address, which is refused unless it is
  `https` (or `http` where allowed) before it is stored, so no input from outside reached the affected case.

### Upgrade notes

- **Channels start waking their agents at the upgrade.** From the first post after it, a post that concerns an agent
  starts its task, and each channel may spend up to `[channels] wake_budget` tokens a day (2,000,000 by default), so an
  installation with many channels may spend many times that. On 18.1 a channel never started a run. To keep 18.1's
  behaviour until you are ready, set `wake_budget = 0` under `[channels]` in `gateway.toml` before the upgrade: 0 turns
  waking off, and a channel can still be given its own budget from its page.
- **Agents in channels are woken only on this release's runtime images.** Finish the upgrade's `runtime.image` step,
  run `deploy/pull-images.sh --workstation` (or the build) again for Workstation, and rebuild custom environments, on
  microVM installs with their root filesystems. An agent whose environment still runs an earlier image can't be woken,
  and the channel says so once. Tasks themselves keep working on earlier images.
- Migrations `0108` to `0111` add channel wakes, files on posts, members' names and the daily budget. None removes
  data; back up as usual.
- New answers a client may meet, all on channels and the memory routes: `409 channel_budget`, `409
  member_name_taken`, `409 one_at_a_time` and `409 memory_off`; a channel post over 16 KiB is `400 invalid_request`
  with the reason `message_invalid`.
- `[relay] idle_timeout` now defaults to 300 seconds (was 60): a model server that stops sending holds a run up to
  five minutes longer before the task fails. Set `idle_timeout = 60` under `[relay]` to keep the old limit.
- Migration `0110_channel_member_names` adds a member's name to `channel_members`. An agent member added before this
  release has no name: it shows by its profile's name, as before, and is woken as before by to-dos, proposals, replies
  to its posts, decisions and reports, and a person's post to the whole channel; only `@` can't reach it. Its owner
  names it in the channel's Members: the row's "…" menu, Rename….
- Migration `0111_channel_daily_budget` makes each channel's wake budget a daily one (2,000,000 tokens a day unless
  you set `[channels] wake_budget`), and every channel starts its first day at 0 (GW-I-386).

### Known issues

- Stopping an agent team just as a helper's message wakes its lead, or as a helper starts, can let that one turn run
  after the team has ended; a helper brought back for another round can keep its waiting turn through a stop. Agent
  teams are off by default (experimental).
- A channel opens at its oldest message; scroll down for the newest.
- An agent's posts in a channel carry its task's title, not the name it was given there.
- On a small local model the agent may not use `read_file`'s PDF reading and look for a PDF library instead; with
  internet access closed it then writes its own parser, which is slow on long documents.

## 18.1.1 (20 November 2026)

A fix release: a shell command no longer fails when another process ends during its cleanup, a previewed page
without scripts says nothing about scripts, a picture too large to preview no longer offers Expand, a route check's
long answer can be read with the keyboard, a model's id is never cut on Settings › Models, and the install guide
names a second installation's settings first. No migration, protocol or configuration change: upgrade in place.

### Fixed

- **A previewed page with no scripts says nothing about scripts (WEB-U-513).** A page of text, pictures and tables no
  longer shows "Scripts are running in a sandbox" or Stop scripts; only Reload.
- **A picture too large to preview no longer offers Expand (WEB-U-517).** In the Files panel, an image over the
  preview's limit (10 MiB) showed its note, "Too large to preview", with an Expand that had nothing to show; it now
  offers only Download, as a page, spreadsheet or PDF over its limit does.
- **A route check's long answer can be read with the keyboard (WEB-U-518).** The server's answer under a failed check
  scrolls when it is long; it could be scrolled only with a mouse. It is now a named area that Tab reaches, in the check
  and in the Models list.
- **A model's id on Settings > Models is never cut (WEB-E2E-144).** It has its own line, wrapping whole if it must,
  with its Verified pill under it, so a long language's wider menu no longer cuts it.
- **A shell command no longer fails when another process ends during its cleanup (RT-I-064).** After each command the
  runtime looks through every process for escaped background children; one that ended between being listed and being
  read (a browser's or an MCP server's child, for example) made that cleanup fail, and the command with it, with
  "escaped process cleanup failed". A process that has ended is now skipped; the runtime's log names the step of any
  other cleanup failure.

## 18.1.0 (20 November 2026)

A feature release: administrators see every running sandbox and can stop an idle one, agent teams work in rounds,
a long task can look back past its summary, a built web app previews as it is, `edit_file` says what it found, eight
draft languages have nearly all of the app's words, and the deploy guide gives measured reference hardware. Two
database migrations (0106 and 0107), applied in place; no configuration key changes.

### Added

- **A built web app's own paths work in the preview (GW-U-223, GW-U-224, GW-I-321).** A default Vite or Create
  React App build names its files from the server's root (`/assets/app.js`), which a preview's address can't serve,
  so the page stayed blank. The preview now moves those paths under its own address in the page's HTML and in its
  stylesheets; scripts are never changed. A static export's own pages open by their links (`/about` answers
  `about.html`). Each previewed page carries a small reporter that tells the Files panel what it couldn't load.
- **Administrators see every running sandbox, and can stop an idle one (Settings › Operations › Sandboxes;
  GW-U-216 to 220, SEC-066, WEB-U-486 to 489, WEB-E2E-129).** Each row names its owner, environment, state and when it
  stops, with its CPU and memory against its size; the page shows the slots in use and anyone waiting. Stop now retires
  an idle sandbox the same way its idle window would: the task and its files stay, its next message starts a new one,
  and its owner reads a notice saying an administrator stopped it. A working sandbox is never stopped. Each stop is
  audited. The page shows nothing of a task but its owner and environment. Settings › Status now says whether a sweep
  left anything behind (a container, a network, or a volume in volume mode) and why, and the page's Left behind section
  gives each one's remove command. One database migration.
- **The agent builds web apps that preview (PROMPT-U-028).** Where a web app can be built (Node, with the npm
  registry among the allowed sites), the instructions say the Files panel previews a built folder under a
  sub-path: build with relative paths (Vite `base: './'`, Create React App `"homepage": "."`) and a hash router,
  and say which `index.html` to open. A default build's root paths and a browser-history router show a blank
  frame in the preview. Instruction version 15; anywhere else the instructions are unchanged.
- **A long task can look back past its summary (CTX-U-023, CORE-E-043, E2E-RECALL-001).** When a long task is
  summarised to fit the model's window, the summarised turns are now kept as text in the task's
  `.tqa/<id>/history.md`, and the summary tells the model to search it before answering about anything earlier. Ask
  about a detail from an hour ago and the agent looks it up with its usual file tools, instead of guessing. A task
  that is never summarised is unchanged.
- **A team works in rounds (ADR-0034's rounds amendment; GW-I-330 to GW-I-342, E2E-AGENTS-040, E2E-AGENTS-041).**
  When a lead task's team has stopped, a follow-up you send it can start the next round: the lead brings back helpers
  by name, each with its history and its copy of the files (or a fresh copy), and adds new ones, and the round has a
  fresh budget and time of its own. The page shows the round ("Round 2"), which helpers are "Not in this round", a
  line where a round starts and each round's own summary. What you write to a helper between rounds is part of its
  task when it comes back. One database migration (0107).
- **Eight draft languages have about 99 % of the app's words (WEB-U-465).** Spanish, French, Japanese, Korean, Malay,
  Tamil, Thai and Vietnamese had part of the app translated; each now has about 99 % of its words, with English where
  a machine translation failed its checks. They stay drafts until a native speaker reviews them; English and
  Simplified Chinese are complete. The Settings menu now widens to its longest label, so no section's name wraps in
  any language.

### Changed

- **The rest of the 17.2 design review (18.1; WEB-U-498, WEB-U-499, WEB-U-501 to WEB-U-504, WEB-E2E-136).** A
  Settings form's Advanced and its other disclosures are quiet toggles beside their bold section labels. The usage
  chart is drawn in ink with its busiest day's tokens on its scale, and each share is its percentage on a thin track.
  Status reads as one list, in one text size. Sign-in, setup, joining and the 404 page show the same lockup as the
  app, the mark with "TensorQuay Agent". On a phone a Models card opens its route when tapped. In the dark theme your
  messages have a thin edge, so they stand apart from the page.

- **`edit_file` says what it found, so a model can fix its next call by itself (18.1; TOOL-U-004, CORE-E-041).** An
  `old_text` that matches more than once lists the matching lines with their text (past ten, how many more, counted to a
  thousand); one that matches nowhere names the nearest lines with their numbers and text, never a looser match; the
  same refused call sent a second time also returns the file's lines around them, and a third still stops the run. An
  edit whose `old_text` and `new_text` are the same is answered "no change" and leaves the file as it was; among real
  edits it is skipped and said.
- **`write_file`'s `create_parents` is optional (TOOL-U-003),** read as false when absent.
- **The text tool-call route reads `tool` or `function` for the tool's name and `parameters` for its arguments
  (PROMPT-U-024),** as the native route does; a call block without a name says which keys it had (`no_name`'s new
  optional `keys`, PROTO-U-044; never a value).
- **The task's header is one quiet line (WEB-U-495, WEB-E2E-135).** The title is in regular type at body size, and
  the workspace it is in (and the profile it came from) follows it in grey on the same line, giving way first when
  room is short. A finished task no longer says "Done" there: the end of the transcript and the sidebar say it, and a
  screen reader still hears it. Every other state (Working…, Waiting for you, Failed, Stopped) stays on the line.
- **A file opens beside the chat (WEB-U-494, WEB-E2E-134).** Expand on a file in the Files panel no longer opens a
  dialog over the conversation: the file takes about 60 % of the page beside the chat, which stays readable and usable,
  and a divider between them can be dragged or moved with the arrow keys; each person's choice is remembered in their
  browser. Full width gives the file the whole page (Show chat brings the chat back), and Escape steps back. Every
  kind of file that previews can be opened this way now, and a web page's preview is never loaded twice. On a phone the
  panel takes the screen as before, with a back arrow.
- **The transcript shows no scrollbar until you scroll (WEB-U-485, WEB-E2E-132).** A long task's transcript had the
  browser's scrollbar beside it all the time, taking its width. Now a thin bar shows over the transcript's edge while
  you scroll it, by wheel, touch, keys or Jump to latest, or while the pointer is at that edge, and fades about a
  second after; it never shows while the page follows a running task's new output. It can be dragged, and it takes
  no width, so nothing moves when it shows. The whole main area scrolls the transcript now, its text still the
  centred column: a wheel or trackpad over the side margins scrolls it, and the bar sits at the area's right edge (the
  Files panel's edge when it is open). Keys, focus and screen readers use the transcript as before. With forced
  colours the system's scrollbar stays.

- **For contributors: the web style check keeps type and radii to the tokens (WEB-U-509).** `pnpm tokens` (part of
  `pnpm check`) now also refuses a font size, weight, line height, letter spacing or radius that isn't one of the
  design tokens, and named colours, in CSS, style objects and class names. A style that must stay off the scale says
  why on its line (`token-lint: allow <rule> (<reason>)`) and is listed in `web/scripts/token-allowances.txt`; five
  are, today. Nothing on screen changes.
- **For contributors: every shared component is in the design reference, with its states (WEB-U-510).** `/design`
  (development and test builds) now draws each component in `web/src/ui` from one registry, in both themes, and
  `pnpm check` fails for a new component that has no entry there. Nothing in the product changes.

- **For contributors: a UX pass on every pull request, and a review of what changed at each release (WEB-E2E-142,
  WEB-E2E-143).** Thirty screens at a desktop's and a phone's width, light and dark, must not scroll sideways, must
  draw with the design tokens' sizes, weights and radii (checked in the page itself) and must pass the accessibility
  check. `pnpm ux:compare` lists the screens that changed since the last release for the release review
  (`docs/release.md`).

### Fixed

- **A long owner address on the Sandboxes page stays in its column (WEB-U-486, WEB-E2E-129).** An address such as
  member@example.invalid ran under the State column with its pill over it; it now wraps after its @ or a dot, as
  People's addresses do.
- **A built web app that keeps its data in the browser previews (GW-U-224, WEB-E2E-140).** The preview runs a
  page in a sandbox without same-origin access, where reading `localStorage` or `sessionStorage` throws, so an app
  that keeps its data there (a to-do list, most small apps) stopped before drawing and the panel told you to use a
  hash router. The page is now lent an in-memory storage that lasts until the preview reloads, and a page that stops
  on an error gets no router advice. The sandbox also blocks forms, so the browser never told an app its form was sent
  and an Add button did nothing: a click on a submit button, or Enter in a form without one, now runs the page's own
  form handler. Nothing is ever submitted: the sandbox still refuses it.
- **A page preview's note reads on one line (WEB-E2E-143).** In the Files panel, "Scripts are running in a sandbox"
  was squeezed to a word or two a line beside Stop scripts and Reload; where the row is narrow, the two actions now
  take a line of their own under it.
- **A button's label is never cut (WEB-U-511, WEB-E2E-141).** A label longer than the room it has, such as a long
  translation in a narrow dialog, now wraps onto a second line inside its button instead of running past its edges.
  Checked in all ten languages at a phone's and a desktop's width.
- **A task that may not lead helpers is told why, never "unknown tool" (TOOL-U-147, RT-I-062, GW-I-329,
  WEB-U-497).** A lead whose team had ended, asked to continue, called its old team tools and was answered three
  times that no such tool exists, while the page said "Couldn't start a helper" each time. Now the gateway says why
  a task may not lead (helpers switched off, the task was a helper, its environment too old, or its team has ended),
  the task is answered in one plain sentence that tells it to do the work itself and say so, and the page reads
  "Can't lead helpers here" with the reason.

- **Status says a sandbox's age in days from two days on (WEB-U-489).** The Sandboxes line said "the oldest for
  224 h"; it now says "9 days". Under two days it still says hours, and under an hour minutes.

### Upgrade notes

- **Two migrations, applied by the gateway at its start, in place, with your data kept: back up the database
  first.** 0106 records an administrator's stop on the Sandboxes page; 0107 adds agent-team rounds. Follow
  [Upgrading to a new release](deploy/README.md#upgrading-to-a-new-release): it backs up with `pg_dump`, and its way
  back restores the dump into an empty database, since a restore over 18.1's tables can't take them back to 18.0.

## 18.0.2 (19 November 2026)

A fix release: a tool call whose number or true/false a model sent as text runs instead of being refused until
the run stopped. No migration, protocol or configuration change: upgrade in place.

### Fixed

- **A tool call whose number or true/false arrives as text still runs (TOOL-U-146).** One model server sends an
  optional number, such as the shell's time limit, as `"30000"` instead of `30000`. The tools refused it, and a model
  that couldn't see why sent it again until the run stopped. The agent's own tools now take an exact number, `true`,
  `false` or `null` written as text where the setting takes no text. Anything else is still refused, and the refusal
  now says what was sent (`expected null or integer, got a string`). Tools from a connected server get their
  arguments exactly as the model wrote them, as before. The shell had lost its own argument rules inside the
  runtime's process-cleanup wrapper, so a blank or `null` optional value reached it too; it now has them.

## 18.0.1 (18 November 2026)

A fix release: a PDF read's step names its pages, the Screen panel's ⋯ menu fits its items and stays inside its
dialog, the expanded screen picture keeps its frame on a phone, and a PDF's page pictures fit the Files panel. The web
app moves to Next.js 16.4.5. No migration, protocol or configuration change: upgrade in place with 18.0.1's images.

### Fixed

- **Two details from the 18.0.1 live look (WEB-U-492, WEB-U-493, WEB-E2E-133).** On a phone the Files panel wrote a
  file's size on two lines beside Expand ("661.6 / kB"); the size now reads on one line, and the actions move under it
  when the row can't hold all three. A PDF read's output in its step scrolled sideways, its paragraphs one long line
  each; it now wraps them, a long address or word included, while a code or text file's read keeps its lines.

- **A PDF read's step names the pages it read, not lines (WEB-U-482).** After reading pages 1 and 2 of a PDF, the
  step said "Read uploads/report.pdf lines 1–2"; it now says "pages 1–2", in every language. The result's own page
  marks decide it, so a PDF saved without its extension reads as pages too.
- **The Screen panel's ⋯ menu is wide enough for its items at desktop widths (WEB-U-483, WEB-E2E-128).** At 1280 and
  1440 px the menu opened no wider than the room to its ⋯'s end and cut its words ("Keep the sign-i…"); where that
  room is narrower than the menu, it now takes the panel's width. A phone's panel places it as before. A menu in a
  dialog opened from the panel (the Screen's or a spreadsheet's Expand) now opens under its button: the panel's bounds
  held it to the panel's strip of the page, where the Screen's ⋯ menu had no width at all.
- **A menu's notes wrap at a readable width, and a menu stays inside its dialog (WEB-U-490, WEB-U-483,
  WEB-E2E-130).** The Screen panel's ⋯ menu, opened from its Expand dialog, set each note on one line, 658 px across the
  window, and on a phone ran past the dialog's edges. A menu item's note and its reason now wrap at 24ch (as the menu
  already read on a phone), and a menu opened in a dialog stays inside it, beside its ⋯.
- **The expanded screen's picture keeps its frame at a phone's width (WEB-E2E-131).** Under Take over, the picture in
  the Screen's Expand dialog took the dialog's whole width at 390 px, and its frame, drawn just outside it, was cut on
  both sides; the dialog now leaves the frame its room.
- **A PDF's page pictures fit the Files panel (WEB-U-484, WEB-E2E-128).** They ran about 10 px past the panel's right
  edge: each page was drawn at the panel's width with its border on top, and the column's scrollbar, which arrives
  with the pages, took more. The border is now inside that width, and the scrollbar's room is kept from the start.

### Security

- **The web app is on Next.js 16.4.5** (it was 16.4.1), past two moderate advisories in which a `'use cache'`
  function's entry could serve one root param's content for another: GHSA-mfr8-8qww-v76h (through `unstable_cache()`)
  and GHSA-vc7v-qv4w-wrv8 (nested `'use cache'` functions). The app uses neither `'use cache'` nor root params, so it
  was not affected. Builds no longer stop to recommend an upgrade (`experimental.agentUpgrade` is off, WEB-U-491).

## 18.0.0 (17 November 2026)

A feature release: the agent reads PDFs and pictures, a desktop sign-in can be kept for a whole task, a folder
previews as a real site, administrators see the sites the network refused lately and can allow them, and each release
now ships prebuilt images for amd64 and arm64. Two database migrations and a protocol revision (15); no configuration
key changes.

### Added

- **A workspace folder can be served as a site for the Files panel's preview (18.0).** Most sites are many files, not
  one page: a pass minted for a folder serves its `index.html` and, by relative address, its style sheets, scripts,
  images and fonts, read-only, for 15 minutes from the last use. The page stays sandboxed with an opaque origin; it
  may load from the internet only what the install's network setting allows, which the browser enforces before a
  request leaves. A built site's own routes answer its page. The pass is forgotten at a restart.
- **Settings › Internet access lists the sites refused lately, with Allow this site (GW-I-323, WEB-U-474).** The
  network proxy keeps the last 200 destinations it refused (host, port, why, how often, when last). An administrator
  sees them under Recently refused; where a rule would open the site, Allow this site opens Add a site with its host and
  port (or the host's rule with the port added), the same form and audit as any rule. Nothing waits for it: the task
  has moved on, and its next connection is decided by the list as it is then. A restarted gateway starts the record
  empty; the log keeps the rest.
- **The agent reads PDFs (PRD item 30; ADR-0040; TOOL-U-145, PDF-U-001, PDF-U-002, CORE-U-092).** `read_file` on a PDF answers
  its text page by page, with page numbers, for every model; on a model that reads pictures, the pages it just read are
  shown as pictures too. The reader is built into the product (oxidize-pdf for the text, hayro for the pictures, both
  pure Rust, pinned exactly), runs inside the task's sandbox, and is capped on file size, pages and text. Before, a PDF
  read as "[binary file]" and the agent had to convert it with a shell tool first.
- **A desktop sign-in can be kept for the whole task (ADR-0039 §6, amended; PRD item 24; PROTO-U-045, RT-I-060,
  GW-I-324, WEB-U-475).** On the Screen panel's ⋯ menu, "Keep the sign-in for this task" keeps what you signed into
  during a Take over across the agent's runs, until you turn it off, clear the browser's sign-ins, delete the task, or
  the desktop reaches the installation's time limit; the desktop keeps running meanwhile (it is no longer retired for
  being idle while the switch is on). Each change is noted in the transcript with who made it, and the panel says when
  it ends. Off, as before and by default, every run
  starts signed out. Protocol revision 15 carries it to the runtime; an older runtime keeps the old behaviour.
- **Prebuilt images for each release, for amd64 and arm64 (REL-U-013, REL-I-006).** From 18.0, a release tag builds
  the gateway, web app and Minimal, Workstation and Desktop runtimes natively for both architectures (Apple silicon
  included), checks them, and publishes them on the GitHub Container Registry as
  `ghcr.io/tensorquay/tensorquay-agent-<name>:<version>`. `deploy/pull-images.sh` pulls the release the checkout is
  on, pins each image by its digest, tags the runtimes so the environments register themselves as built ones do, and
  prints the same three lines for the install's step 1 as `deploy/build-images.sh`: a few minutes in place of a build
  of 20 to 45. Building from source stays as it was.

### Changed

- **The task page's first scripts are 14 KiB lighter (WEB-U-472, WEB-U-473).** The code that draws a turn, the copy
  it shows, and the validators of answers the page reads later (a workspace, an upload, a task's key uses, a run's
  changes, a folder's page, the accounts, a desktop's notices) load when they are first needed; a task without a turn
  never downloads them, and a message box given focus loads them ahead of the first turn. The page's first load is
  225 KiB gzip of JavaScript, 15 KiB under the 240 KiB line it is held to, where 17.4.1 had 1 KiB of room; nothing on
  the page changes.

### Fixed

- **The Screen panel's picture no longer shows a dark box before the desktop's first frame (WEB-U-477).** For about a
  second after the panel connects to the desktop (as when a task's page opens), the picture was the screen client's
  own dark backdrop, not the desktop, whose bare root is white by design; it now shows the panel's surface until the
  first frame arrives.
- **Clear the browser's sign-ins stays offered while a task keeps its sign-in (WEB-U-476).** With the switch on, a run's
  end keeps the desktop browser's sign-in, but the Screen panel's menu said "The browser is already signed out: each run
  ends that way" and refused the clear once a run had ended after the Take over. The panel now reads the switch's own
  notices: a sign-in may remain past a run's end while the task kept it at that end, and the switch turned off ends it.
- **A desktop browser that died is started again (RT-I-061).** The runtime kept the session's browser once started and
  never looked at it again: after a crash, a kill or an out-of-memory end, the next run sent its keys to no window.
  Each run's start and each reset now see that the browser's process has exited and launch it again, as ADR-0039
  section 6 says. The launch reads only the new browser's port file: a killed browser leaves its own behind, and
  reading it first made the relaunch fail at once (TOOL-U-043, WEB-E2E-125). Before, in 17.4 a run that started after
  the browser died had none until its end started one; with a kept sign-in (new in 18.0) no run's end did, so the
  browser stayed gone.
- **A task deleted while the container engine fails keeps nothing behind (GW-I-325).** If the engine refused the
  sandbox's removal at the delete and again on the failure path, nothing tried again until the gateway restarted, so
  the deleted task's sandbox, screenshots and browser profile stayed. The removal is now retried in the background,
  and the task's files go once it succeeds. Found by the 24-hour soak.
- **A long name is never cut without a sign (WEB-E2E-124).** A name longer than its space wraps whole, a long word
  broken anywhere: a dialog's title, a channel's name, members, posts and task board. Where a row is one line by
  design (a channel's heading, a file's row in the Files panel, a picker's choice), the name ends in an ellipsis and
  the whole name is its tooltip and accessible name. Before, some were cut with no sign, and a channel page or the
  share dialog could scroll sideways.
- **Caps Lock types capitals on the Desktop under Take over (RT-I-059).** With Caps Lock on, a Mac viewer's letters
  came out lower case: the screen sharer added Shift for each capital while the desktop's own Caps Lock was also on,
  and the two cancelled. A viewer's Caps Lock no longer toggles the desktop's; letters arrive as typed, and Ctrl+A and
  other layouts' symbols are unchanged.
- **Only the sidebar's task list scrolls (WEB-E2E-123).** With a long task list the whole sidebar scrolled, taking New
  task, Workspaces, Channels and Search out of view. Now the brand row and those links stay at the top, the account
  row at the bottom, Search at the top of the list, and only the tasks scroll between them.
- **The agent can look at a picture in its workspace (CORE-U-090, TOOL-U-143).** When the agent reads a picture
  file with `read_file` (PNG, JPEG, GIF or WebP, recognised by its content), a model that reads pictures is shown
  the picture itself: the latest three read in a run, within the request's room. A model that doesn't read pictures
  is told so in plain words. Before, the agent got only "[binary file]", so it could convert a photo to JPEG and
  still tell the person it couldn't see it.
- **An attached iPhone HEIC photo tells the agent how to see it (CORE-U-091, TOOL-U-144).** No model reads HEIC, and
  the product ships no HEIC decoder: the agent is told the file is a HEIC photo, to convert it to JPEG or PNG in its
  workspace with a tool it can install or write, and to read the converted file, which it then sees; when it can't
  (no network for a tool), it asks the person for a JPEG or PNG. Before, it got a bare path and no hint.
- **A message whose environment couldn't start is kept, and the page says so.** A first start that failed (the
  sandbox could not be created, the runtime exited before it registered, or the model's decision engine was gone)
  told only the open stream; after a reload the message was gone without a trace. The task's queued list now keeps
  it as dropped with the start's reason, the stream hears the queue change, and the composer reads "Not sent,
  because the environment couldn't start" with Send again and Dismiss, as for a run that failed.
- **Desktop menus and tool bars at the top of a window are marked again.** Since 17.1, an element whose box lay
  outside the focused window's frame got no mark; the frame's position came from a tool that, under the desktop's
  window manager, placed it about 20 pixels too low, so the menu bar and the tool bar of an application such as
  Mousepad or LibreOffice had no marks and the agent could not click them by mark. The frame is now the window's
  real client area.
- **A model that can't be reached says so, and a task on it stops waiting (GW-I-320, WEB-U-469).** When a call to a
  model's server can't connect (the server stopped, or its address is gone), the model menu reads "Not answering
  right now" on that model and New task starts on another model. A server that stays down for more than 30 seconds
  is answered for at once, with one real try every 10 seconds, so a task on it fails quickly instead of each try
  waiting for the connection; a server down only briefly (a restart) is still tried on every call, so a task's own
  retries reach it when it's back. Before, a stopped model looked available and a message on it showed "Sending…"
  for 20 seconds before failing.
- **A task's page catches up when its live updates are held back.** Through a proxy that buffers the event stream,
  the task's header could read Done while the transcript stayed on "Working…" with a Stop button, and nothing let
  you send. The page now notices a run the task's record says has ended, or a stream that never opens, reads the
  missing events itself and reopens the stream from where it got to; the Send button follows the record, so you can
  write while the page catches up. Silence alone changes nothing: a long quiet step stays a working run.
- **Deleting a team's lead task with its helpers now removes the helpers' own copies and the team's messages
  (GW-I-108).** Each helper's copy of the lead's files is deleted with the helper's task, whether the helper is
  deleted on its own or with its lead, and the purge removes it within minutes; a copy you started another task in
  stays yours. The team's message log goes when the lead's task is purged. Before, in 17.4.1 and earlier, both
  stayed for good: the copies, still listed among the person's workspaces, with their files on disk, and every
  message the team had sent. Deleting the lead's workspace with its tasks is refused while the lead has helpers
  (`409 has_helpers`), as deleting the lead alone is, and the web app says what to delete first; before, the
  workspace's tasks went in bulk and the team kept running for a deleted lead.

### Known limits

- **A browser that dies while no run is going stays gone until the next run starts or the next reset (RT-I-061).** A
  Take over in between finds the desktop without the runtime's browser; a message to the task starts a run, which
  starts it again.
- **A changed Desktop limit applies to desktops that start after the change.** The screenshot and action caps go to
  a desktop when its task's environment starts, and a desktop already running keeps the caps it started with, as the
  Limits page says beside each limit. To apply a new cap to a running task, stop the task and start it again.
- **Under Take over, a key sent within a few milliseconds of a click can be lost** while the desktop's browser moves
  its focus. Type at a person's pace, or click once more and send the key again. The agent's own actions are not
  affected: each one waits for the screen to settle first.
- **The PDF reader's misses are its engines' (ADR-0040).** A form's field values, and text in a font with no
  ToUnicode map, read wrong or empty; a model that reads pictures sees the page as it looks.
- **On the Firecracker backend, a task's disk is slower than the host's (PERF-012).** Inside a microVM,
  sequential writes run at about 55 to 60 % of the host disk's speed, random writes at about 30 to 40 % and reads at
  60 to 85 %, as in every release since 17.0. On the Docker backend, the default, each is 93 % or more.
- **In Safari, a previewed page whose script keeps the processor busy stops the app responding until the script
  ends.** Chromium-based browsers (Chrome, Edge) run the preview apart and stay responsive, as WEB-E2E-122 checks;
  WebKit runs it on the page's own thread (8 s in the test's busy page). Close the preview or use **Stop scripts**
  once the page lets go. A Safari-safe way is planned for 18.1.
- **Three small display issues, fixed in 18.0.1.** A PDF read's step names the pages it read as lines ("lines 1–2"
  for pages 1 and 2); the Screen panel's ⋯ menu cuts its descriptions short at desktop widths, though each item works
  as described; and a PDF's page pictures in the Files panel run a little past the panel's right edge.
- **A lead task leads one team (experimental agent teams).** Once its team has stopped, a follow-up to the lead task
  is done without helpers. The lead may still try to start helpers it used before, and each try shows as "Couldn't
  start a helper". To take a helper's part further, write to that helper, which keeps its work and files; for a new
  round, ask a new task to lead ([Helpers](docs/user-guide/helpers.md#stop)). Planned for 18.1: rounds.

### Upgrade notes

- **Two migrations, applied by the gateway at its start; back up the database first as usual.** 0104 adds the task's
  `keep_sign_in` switch (off for every existing task), 0105 widens the screen notices' kinds for the switch's two
  notices. Neither removes data (GW-I-324; the upgrade fixture moves to 105).
- **Protocol revision 15: rebuild or pull every runtime image (PROTO-U-045, PROTO-U-046).** The Minimal, Workstation
  and Desktop runtimes carry the new revision in their labels; a 17.4 runtime still works against the 18.0 gateway but
  keeps the old behaviour (every run's end empties the browser's profile, and the kept-sign-in switch has no effect on
  it). Pull with `deploy/pull-images.sh` or build with `deploy/build-images.sh` from the v18.0.0 tag, then start the
  gateway and web with `--force-recreate`, as the install guide says.
- **No `gateway.toml` key is added, renamed or removed** (`deploy/examples/gateway.toml` is unchanged since 17.4.1),
  and no compose file, port or environment variable of the stack changes. The install guide's step 0 now offers the
  pull in place of the build.
- **The kept sign-in and the desktop's idle retirement:** with the switch on, a task's desktop is no longer retired for
  being idle; it ends at the installation's desktop time limit, as before for a busy one (RT-I-060, GW-I-324). Nothing
  to configure; worth knowing for a host that counts on idle desktops giving way.
- **The network proxy's Recently refused record is in memory (GW-I-323):** empty after a gateway restart, the log keeps
  the history. No retention setting.

## 17.4.1 (12 November 2026)

A fix release of the web app, the image builds and the install guide, and the system-call library past one
advisory. No migration, no protocol change.

### Fixed

- **A long name or host no longer pushes a Settings table's actions off the screen (WEB-E2E-120).** A key's name, a
  site's host, an email or a display name longer than its column wraps inside it, and its row grows a line. Beside a
  key's note, its words are cut first and its link wraps second, so an everyday key's name stays on one line and its
  address whole at 1024 px and wider. Before, in 17.4.0 too, the table scrolled sideways and the row's Edit and ⋯ left
  the screen.
- **A Settings table that doesn't fit its area shows its rows as cards (WEB-E2E-119).** Beside the expanded sidebar
  from 1025 px, and in windows of about 920 to 1019 px with the rail, some tables needed more room than their area
  had: Decision engines, Environments and API tokens scrolled sideways and hid a row's actions, or squeezed an
  everyday name onto two lines. Each table now measures itself, as it loads and whenever its area or its content
  changes, and shows its rows as cards where it doesn't fit and as a table where it does. Before, in 17.4.0 too, only
  an area under 600 px showed cards.
- **A page preview says when the page needs the internet (WEB-U-467).** Previews run offline, so a page that loads a
  library from a CDN or live data from an API showed "Loading…" or an empty view with no word why. The panel now says
  so in a line under the preview's bar, naming up to three of the hosts the page loads from (then "and N more") and
  suggesting the download; a self-contained page looks as before. The preview stays offline.
- **Image downloads survive a dropped connection (REL-U-012).** When the images are built, every download a
  checksum guards (Go, npm, the guest kernel and Firecracker) is tried again after a network error, a TLS drop
  included. A slow but steady link finishes however long it takes; a try ends only when it stalls or crawls, and a
  lasting failure names the URL.
- **Engine budgets read to the nearest (WEB-U-461).** Both of a budget's figures round to the nearest, so a limit
  always reads the same; only when a use would read as its limit does it move to the next figure: "29.9M of 30M"
  with headroom left, "30.1M of 30M" just over, and "29.9M of 29.9M" exactly at it. The budget form's summary
  restates the numbers as typed ("30 000 000 tokens").
- **The task summary's exact token counts (WEB-U-461).** Its tooltip gives the token counts exactly ("218 469
  input"), as a short count's tooltip does, and screen readers now get its details too.
- **The Settings menu holds still (WEB-U-460).** It shows the current section before the page is first drawn, and
  again when a wider window brings the menu back or the fonts finish loading.
- **Usage counts requests one way (WEB-U-461).** Each day's requests read exactly, as the period's summary does
  ("1 234 requests"); token counts stay short.
- **A sent picture uses the transcript's whole width (WEB-U-464).** On a narrow screen it no longer leaves room for a
  scrollbar a phone doesn't draw, and in a very narrow column it keeps 48 px instead of vanishing.
- **The install guide gets a new user through on Linux and rootless Docker (deploy/README.md).** It says how a model
  server on the host is reached from a container on Linux (no `host.docker.internal`, and not on `127.0.0.1`); step 1
  sets the rootless daemon's socket and group itself; it warns that a build moves the image tags every installation on
  the host follows, and how to pin an installation's images by ID (`[runtime.builtin_images]` included) and keep them
  with tags of its own, since with Docker's containerd image store a build deletes the images it replaces; how to
  start a new build's images and check them; how to see which image an environment runs; the sandbox pool check takes
  the pool as an argument; and the storage root's own filesystem is a recommendation, with the reason.

### Security

- **The system-call library is rustix 1.1.6** (it was 1.1.5), past RUSTSEC-2026-0486. Its one affected call here,
  the sandbox's read-back of a file ACL, always passes a non-empty buffer, so the unsound zero-length case was not
  reached.

### Upgrade notes

- No migration, no protocol change. The web, gateway and runtime images are new; build them from the v17.4.1 tag
  and start the gateway and web with `--force-recreate`, as the install guide now says. A browser that holds an old page reloads it on the next navigation.

## 17.4.0 (10 November 2026)

An improvement release of the web app, and the runtime's MCP client library past three advisories. No migration, no
protocol change.

### Changed

- **The MCP client library is rmcp 3.9.0** (it was 3.4.1), past RUSTSEC-2026-0457, -0461 and -0462. None of the
  affected code was built in.
- **Releases are tagged.** Each release is a `vMAJOR.MINOR.PATCH` tag with a page on GitHub's Releases; the README
  and the install guide start from the newest release, and CONTRIBUTING.md says how branches, pull requests and
  releases work.
- **Settings menu (WEB-U-460).** From 768 px the section menu stays in view while a long section scrolls; a menu taller
  than the window scrolls on its own, with the current section in view.
- **Token counts in short form (WEB-U-461).** 2.8M instead of 2 824 643, in each language's own way (282.5万 in
  Chinese). On the Usage page and in an engine's budget, the exact number shows on hover and is what screen readers
  read.
- **A folded group shows the step it is on (WEB-U-462).** While a task runs, a folded activity group is headed by its
  live line (the step, a soft shimmer and the time) instead of a static "Working…".
- **The account menu (WEB-U-463).** Your email and role, then Settings, Usage (administrators), Language, Help, Send
  feedback, API tokens and About, each with its icon. Theme moved to Settings › Account.
- **Sent images show as pictures (WEB-U-464).** Under your message, an image you attached shows as its picture and
  any file opens its preview in the Files panel with one click.
- **The task list's ⋯ is part of its row (WEB-U-449, WEB-E2E-114).** It shows inside the row's hover backdrop at the
  row's end, square and evenly inset, its corners concentric with the row's, with no fill of its own; its own hover
  is a quiet tint. A long title fades out under it instead of being cut, and the row's marks give way while it
  shows. It shows on hover, on keyboard focus and while its menu is open, never because a click left focus behind,
  so one row at a time shows it. On a phone it always shows, calm, and titles end before it. A row's title no longer
  underlines on hover.
- **A lead task's row reads as one row (WEB-U-450).** Its chevron sits on the sidebar's left edge with its title just
  after it; its helpers start where its title starts; an open lead's ⋯ stays on its own line.
- **The whole app is one type step bigger (WEB-U-451).** Body text is 16 px on a 24 px line, small text 14, the
  sidebar, the Settings menu and the menus 15, labels 13, page headings 22 and a task's title 18. Controls are at
  least 32 px high and list and menu rows 36 px (44 px on touch screens, as before). Every size comes from one set
  of tokens. The Settings column is 800 px wide (it was 760) and menus up to 240 px, so they hold what they held; a
  table's controls stay 32 px and its two-line rows are 68 px.
- **The sidebar's top block, and one left edge (WEB-U-452, WEB-U-453, WEB-E2E-115).** New task, Workspaces and
  Channels sit together at the top, then the tasks; the account alone at the foot. The logo, the icons, the group
  labels and the task titles share one left edge, and the spacing is even. On the rail the logo sits on the icons'
  axis and each icon shows its name in a tooltip; no item whose name shows repeats it in a browser tooltip. The
  phone's drawer follows: the same order, its rows inset as the sidebar's.
- **One tab style everywhere (WEB-U-454, WEB-U-455, WEB-E2E-116).** The Files panel's tabs, a channel's To-dos and
  Members, and Keys' Mine and Shared look and work the same: the chosen tab is a soft filled pill, the others plain
  labels that tint under the pointer, with no underline and no bold. The arrow keys move between the tabs and choose,
  Home and End go to the first and last, and only the chosen tab is in the Tab order. Tabs wider than a phone's screen
  scroll sideways in their own row.
- **The task header uses the full width (WEB-U-456, WEB-E2E-117).** A task's header runs across the main area: its
  title and state at the start, the model and environment pickers, Files and ⋯ at the end, while the conversation keeps
  its centred column; with the Files panel open it ends where the panel starts. A long title gives way first, then the
  pickers show their icons, and nothing wraps. New task's header and a channel's header span the page the same way. On
  a phone nothing changes.
- **A compact composer (WEB-U-457, WEB-U-458, WEB-E2E-118).** At rest the message box is one row, about 52 px instead of
  122: + at the start, your text, then Send (or Stop while a run goes) at the end. It grows with your text, line by
  line, above + and Send, which stay where they are; files attached and messages waiting for the agent show as chips
  above the text, only while there are any. Its focus is a thin border in the focus colour instead of a 2 px ring. New
  task's box starts the same, at two lines while its placeholder shows the keyboard hint.

### Fixed

- **A sent picture's frame hugs the picture (WEB-U-464).** A wide picture no longer has an empty band beside it, and
  on the narrowest screens a picture shrinks to fit its message.
- **The Settings menu and engine budgets (WEB-U-460, WEB-U-461).** Only the menu scrolls to show the current section,
  never the page, an administrator's section included; a budget's short figures never misstate where it stands
  ("29.9M of 30M tokens" with headroom left, "30M of 29.9M" when spent), and its tooltip and screen readers get the
  exact figures.

### Upgrade notes

- No migration, no protocol change. The web and runtime images are new (the runtime for its MCP client library); a
  browser that holds an old task page reloads it on the next navigation.

## 17.3 (8 November 2026)

A fix release of the web app: no migration, no protocol change, no gateway or runtime change.

### Changed

- **The composer (WEB-U-427, WEB-U-428, WEB-U-431, WEB-U-020).** Its two buttons share one round icon style, and
  Send is filled only while there is something to send. The box is two lines when empty and grows to eight; the
  keyboard hint sits in the placeholder until the first message. An image or a file on the clipboard pasted into the
  box attaches at once (an unnamed image as "pasted-image-N.png"), as a drop does; pasted text stays text. While no
  sites are allowed, one quiet line under the box says so, with Allow sites for an administrator. Suggestions are
  chips of one style that wrap.
- **Live activity (WEB-U-436 to WEB-U-441, WEB-E2E-103 to WEB-E2E-106).** While the agent works, the last line names
  the step ("Reading README.md…", "Running the tests… · 12 s") with a soft light across its words. Each tool call is
  its own line from the moment it starts, with a small turning mark, and settles into its done line with how long it
  took; a running command's output grows in its card. The model's thinking streams in an open panel under the line
  and folds to "Thought for 12 s" once the answer starts; the caret follows the last word and blinks. One calm mark
  beside the task's title, in its sidebar row and in the tab title says a run is under way.
- **Settings read the same everywhere (WEB-E2E-107 to WEB-E2E-113, WEB-U-442 to WEB-U-447).** Every section opens
  with its name, one line saying what it is and its primary action. Lists have one Edit control, never an underlined
  link; green is only for a check that passed, a plain state is a muted pill. A table's cells are two lines at most on
  even rows: a long line is cut with "…", whole in its tooltip and on the item's own page (an environment's check, a
  route's key, a limit's note); numbers sit on the right; the name column takes the room. Keys has one primary Add;
  a route's source sits on its own line. The sidebar's Show more is a small button, and the open task, the open
  helper and the active Settings item share one selected fill. The workspace filter is a picker on a phone.
- **The pickers and menus (WEB-E2E-102 and the 17.3 rows for the run picker, menus, the route key field, the task
  menu and check rows).** The run picker, the collapsed sidebar rail, menu heights on short screens, the route's key
  field, the task menu's "Keep environment on" note and every settings form's check rows follow the guidelines.
- **UI-GUIDELINES** state the above (§5b, §5c, §7, §8) and the weights the app ships (400 and 700).

### Fixed

- **A click right after a save reaches the next page (WEB-U-105).** A settings page's leave guard could outlive its
  page for a moment after a save and swallow the first click on the list it returned to.

### Upgrade notes

- No migration, no protocol change. The web app's scripts are new; a browser that holds an old task page reloads it
  on the next navigation.

## 17.2 (8 November 2026)

A fix release: no migration, no protocol change.

### Fixed

- **A slow local model passes its check (GW-U-092).** A local route whose model passed the check's tool call and
  round trip, and was still answering when the check's own time ran out in its last step, failed with "timeout". It
  now passes, with "Verified, but slowly" and the step it didn't finish named (`line_breaks_unverified`). A model that
  goes silent past the relay's idle limit still fails, in any step, as its tasks would; running out of time before
  the round trip still fails; hosted routes keep their minute.
- **Applications opened from a Desktop session's shell reach the display (TOOL-U-141).** The shell cleared its
  commands' environment, so the desktop's `DISPLAY` and session bus never reached them and an application failed with
  "cannot open display". A Desktop session's commands now get both; other shells never do.
- **Adaptive thinking is shown, summarized (LLM-U-055, LLM-U-057).** On the newer Messages models the thinking text
  is omitted unless asked for, so the task page showed "Thinking…" with nothing to read. A route with adaptive
  thinking now asks for summaries, and the page's live thinking shows what the model works through.
- **The channel page says which agents aren't running (WEB-U-426).** An agent reads a channel only while its task
  runs. Above the message box, the page now counts the agents that aren't running, says to open each one's task and
  ask it to work in the channel (or to ask its owner, for another person's agent), and lists them with their tasks
  linked. English and Simplified Chinese; the user guide says the same.

### Upgrade notes

- No migration. A route's check verdict is read again at its next check.

## 17.1 (7 November 2026)

A fix release: no migration, no protocol change.

### Fixed

- **Adaptive thinking on Messages routes (LLM-U-055, LLM-U-057).** Newer Messages models refuse a thinking budget.
  A Messages route whose reasoning policy has no `budget_tokens` now sends adaptive thinking with the request's
  effort, and refuses a temperature. Such a route sends no earlier thinking blocks back: the protocol binds each
  block to the conversation before it, and the agent's history changes between steps. Routes with budgets are
  unchanged.
- **The conversation is cached, not only its prefix (LLM-U-056).** With a Messages route's cache hint set, the latest
  message carries a cache breakpoint too.
- **A stalled accessibility tree never holds the screen (TOOL-U-138).** Each tree call is bounded (3 s; a whole
  window's walk 10 s). Past the bound the screenshot is still sent, without that application's elements.
- **No marks where the tree's positions are wrong (TOOL-U-139).** An element whose box lies outside the focused
  window's frame gets no mark; it stays listed for its accessibility actions.
- **Typed line breaks and tabs are keys (TOOL-U-140).** Text typed into a desktop application goes in runs with real
  Return and Tab keys between them.
- **Spreadsheet reading uses calamine 0.38.0** (RUSTSEC-2026-0436).

### Upgrade notes

- No migration. A route saved with adaptive thinking can't be read by 17.0: a gateway taken back to 17.0 refuses to
  start while such a route is stored. Delete those routes before going back.

## 17.0 (3 November 2026)

The initial release: an on-premise AI agent platform with sandboxed agents on Docker or Firecracker microVMs,
a web UI, a desktop environment for computer use, and channels where agents and people work together. What it does
and how to install it is in the [README](README.md).
