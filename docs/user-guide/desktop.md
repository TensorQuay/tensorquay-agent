# The desktop

<!-- Tests: WEB-U-241, WEB-U-242, WEB-U-243, WEB-U-244, WEB-U-245, WEB-U-246, WEB-U-247, WEB-U-248, WEB-U-259, WEB-E2E-037, GW-I-498, GW-I-499, GW-I-607, GW-I-608, WEB-U-779. -->
Some work can only be done on a screen: a form that works only in a real browser window, a site you need to sign in to,
or an application with no command line. For this kind of work, a task can run on a desktop. This is a screen with a
browser, a terminal, a file manager and an office suite. The agent looks at the screen and clicks, types and scrolls on
it. You can watch it work, step in to take control, and replay what it did afterwards.

## When a task gets a desktop
A task has a desktop when it runs on an environment with the **Desktop** tool, such as the ready-made **Desktop**
environment. Choose it in the task's environment picker, like any other environment (see [Tasks](tasks.md)). An
environment without a desktop starts faster and uses less memory, so most tasks don't need one. A desktop always runs in
Docker, also on an installation that runs tasks in microVMs; a task whose files are in a microVM can't switch to it, and an
installation with microVMs alone has none. Your administrator
sets how many desktops can run at once; when they are all in use, a task says "Waiting for a free desktop" and, with
others waiting before it, how many ("· 2 ahead").

The switch is always yours to make: the agent doesn't suggest it. The task keeps its files and history when it
switches, and your next message carries on. If no desktop environment is offered, ask an administrator, who can add it
to an installation that runs already
([Adding Desktop or Workstation to an installation](../../deploy/README.md#adding-desktop-or-workstation-to-an-installation)).

## Watch the screen
In a task with a desktop, the **Screen** button in the task header shows the screen in the panel beside the
transcript. The **Screen** tab sits next to **Files** and **Changes**. The first time the agent acts on the desktop, the
panel opens on the **Screen** tab by itself, once per task. If you close it, it stays closed for that task until you
open it again. While the agent is acting on the desktop, the **Screen** button shows a dot and its tip says "Screen:
the agent is using the desktop", so you can see it start with the panel closed.

The screen is live. A line above it says what is happening, such as "Watching. The agent is working." **Expand**
opens the screen wide beside the chat, as a file's preview opens, with the same line and buttons, so you can take
over and sign in there. **Full width** gives it the whole task area, **Show chat** brings the chat back, and the ✕
(or Escape) goes back to the panel. While you have control and the keyboard is in the screen, Escape goes to the
desktop: press it twice to give the keyboard back to the page, then once more to go back. Other things the panel may say:

- "The desktop isn't running. It starts when you send a message." The desktop runs only while its environment is up.
  When the environment isn't running, the panel shows the replay instead (see below).
- "This desktop is open in four tabs. Close one to watch it here." You can watch the same desktop from up to four tabs.
- **Reconnecting to the desktop…** after the connection drops: the panel connects again by itself.
- "The screen isn't available. Trying again…" when the desktop's picture can't reach the panel; the panel keeps
  trying. After two minutes it says "The screen isn't available. Still trying. The agent's work on the desktop isn't
  affected.": the agent reads the screen inside its environment, not through this picture.
- "This task's environment has no desktop.", "Only the task's owner can see its screen." or, for a task that is gone
  or a wrong link, "This task's screen can't be opened." when the screen can't be opened at all.

Only you see your task's screen. A person you share a workspace with, a channel's members and administrators never
do.

## Take over and Hand back
While you watch, the screen is view-only: your clicks and keys don't reach it. To use the desktop yourself, for
example to sign in to a site, choose **Take over**. This stops the agent's current run, as **Stop** does, so the agent
never moves the pointer under your hand; while the agent works, the panel says so under the button: "Taking over stops
the agent. After you hand back, send a message to let it carry on." The panel says "Stopping the agent before you take over…" until the run has stopped and
the desktop's browser has been reset, which takes a few seconds at most; then you have control, and a sign-in lasts
for the agent's next run. It says "You have control. When you're done, hand back, then send a message to let the agent
carry on." If the run takes too long to stop, you get control anyway, and the panel says "You have control. The agent
may still be stopping, so a sign-in now may not last: wait until this line changes." Once the run has stopped and the
browser has been reset, the line changes to the usual one, and a sign-in lasts. If Take over gets no answer at all, the panel says "Take over
didn't go through. Try again." If the desktop couldn't clear the browser when the last run ended, the panel adds
"Earlier sign-ins may still be in this browser. Clear them before you sign in.", with **Clear sign-ins** beside it (also in the ⋯ menu); clear them first. Keys go to the desktop while the screen has focus. Press Escape twice to move focus out of the screen again.

While you have control, the agent doesn't work. A message you send waits in the **Waiting to send** block until you
hand back, as a message waits behind a run. The block says "goes as one message when you hand back the desktop", and
you can remove the message with its ✕ until then. When you're done, choose **Hand back**. Handing back doesn't start
the agent by itself: your next message does (or the one waiting), and the agent sees the screen as you left it. Until
then the panel says "You handed back the desktop. Send a message to let the agent carry on." The transcript notes each
change, for example "You took over the desktop." and how long you had control before you handed it back. It never records what you typed. Only one tab
has control at a time; the others say "Another tab of yours has control. Hand back there, or close that tab."

Control is yours for as long as you need it: it lasts until you hand back or close the page with the desktop's screen.
Nothing ends it by itself, however long you take: the desktop doesn't stop as idle, at the installation's time limit or
to make room for another Desktop task while you have control, and your sign-in to TensorQuay Agent doesn't run out
either. After you hand back, it lasts at least about an hour more, or less if your administrator set shorter sign-ins. Only a
change of your access to the task, the end of your sign-in by you or an administrator (signing out in another tab, a
new password), or a restart of the server takes it back sooner. If you were signed out, the panel says "You were signed
out, so the desktop was handed back. The text you were writing is kept.", with **Sign in**. Another task on the same workspace doesn't take the workspace from it either:
its work waits until you hand back. Once you hand back, the desktop counts as idle from that moment, not from the end
of the agent's last run, so it doesn't stop just as you give it back. If it went past the installation's time limit
while you had control, it stops soon after you hand back.

Nothing is copied between your computer and the desktop: `Ctrl V` on the desktop pastes what was copied there. Type a
password by hand, letter by letter; put longer text in a message or attach it as a file, and the agent has it in the
task's workspace.

LibreOffice on the desktop may now and then miss a double-click, for example on a sheet's tab. If a double-click by the
agent doesn't open what it should, the agent sees on the screen that nothing opened and can try again; if you have
control, double-click again.

## Sign-ins
If the agent needs to work in an account, take over and sign in yourself. Never give the agent a password in a
message. A sign-in lasts while the task's desktop keeps running, as the panel says while you have control: "A sign-in
here lasts while this desktop keeps running, until someone clears its sign-ins." When a run ends, or you stop it, the
browser stays as the agent left it, with its pages open and anything it started still playing, so you can look at
the result or take over from there. The desktop stops after sitting idle for a while, when its place is needed for a
waiting Desktop task, or at the installation's time limit (never while you have control), and its sign-ins go with
it; to hold it longer, keep the sign-in (see [Keep the sign-in for this task](#keep-the-sign-in-for-this-task)). A
new environment, another task on the same workspace, and anyone you share the workspace with all start signed out.

To end a sign-in at once, open the panel's ⋯ menu and choose **Clear the browser's sign-ins**, then **Clear sign-ins**
to confirm. This empties the desktop browser's sign-ins, cookies and site data. It doesn't sign you out of applications
on the desktop, which keep their own. It is available only when the agent isn't working, and only once something has
used the browser: before the first run or Take over, and right after a clear, the menu says "Nothing to clear: the
browser hasn't been used since it started or was last cleared." The panel says
**Clearing the browser's sign-ins…** until the desktop confirms, then "The desktop browser's sign-ins were cleared."
If the browser couldn't be cleared, or the desktop didn't confirm in time, the panel says so: "The browser's sign-ins
couldn't be cleared, so they may remain. Try again." or "Clearing the browser's sign-ins wasn't confirmed, so they may
remain. Try again." The transcript notes the outcome too; under the panel, the line goes once a run starts or at your
next Take over.

### Keep the sign-in for this task
<!-- Tests: WEB-U-475, GW-I-324, RT-I-060. -->
To work in an account over several messages, open the panel's ⋯ menu and turn on **Keep the sign-in for this task**.
It is off unless you turn it on, and the menu says what it does: "The desktop stays on between your messages, so its
browser stays signed in, until you turn this off or clear its sign-ins." Without it the desktop stops after sitting
idle, and the sign-in with it. Under the panel, a line says what ends it: "The desktop keeps running meanwhile. The sign-in ends when its
sign-ins are cleared, this is turned off, the task is deleted, or the desktop reaches the installation's limit of …
hours." (with your installation's own number: 8 by default). While the switch is on, the desktop isn't stopped for sitting idle
between your messages, so the sign-in waits for you; the installation's time limit for a desktop still ends it, as the
line says. Anyone who may send to the task can turn the switch on or off, and the transcript notes each change and who
made it: "The desktop browser's sign-in is kept for this task." or "The desktop browser's sign-in is no longer kept: its
sign-ins are cleared now, or when the current run ends." Turned off between runs, the browser is cleared at once and started again; turned off during
a run, that run's end does it. If the switch couldn't be changed, the panel says "The setting didn't change. Try
again." **Clear the browser's sign-ins** works as before while the switch is on. The switch is for a task with a
desktop; switching the task to another environment turns it off.

What is kept is the desktop browser's own store, inside the environment: a new environment, a forked task, another
task on the same workspace and a person you share the workspace with start signed out as before, and signing out
everywhere, a restart of the environment and deleting the task end it. One limit to know: a site that keeps you signed
in only for the browser's session (until the browser closes) stays signed in only while the browser stays open. If the
desktop had to start the browser again at the end of a run, that sign-in is gone, while the sign-ins a site saved for a
set time remain. The panel's lines don't tell the two apart: if a site asks you to sign in again, take over and sign in
once more.

## What the agent did, step by step
Each thing the agent does on the desktop is one line in the transcript, in plain words, such as "Clicked “Save”" or
"Pressed ctrl+s", naming the element it acted on. Open the line to see the screen **Before** and **After** the action.
When the agent looked at the screen, the line shows **What the model saw**. On such a picture, "The numbers mark the
elements the agent could act on." Choose a picture to open it wide.

## Ask to see the screen
Ask the agent to show you how something looks now, for example a form before it is sent. It saves the screen as a picture
in the workspace, in the `screenshots` folder, and shows it in its answer. The picture has no numbers on it. Choose it
to open it large.

- It is a file like any other: everyone who shares the workspace can open it, it goes along when the files are downloaded,
  and it stays until someone deletes it.
- If the workspace is a Git repository, saved pictures are left out of it. To put one in, use `git add -f` or copy it to
  another folder. A project whose own `.gitignore` takes pictures in (`!*.png`) takes these too; the agent then says that
  the picture may be committed.
- Password fields of the window in front and of the browser's pages in sight are covered, and so are fields that a page
  itself calls a password, a one-time code or a card's number. What can't be known is not covered: a password in a text,
  a mail or a terminal, and one shown as text by an application, or by a page that doesn't say what the field is. Look
  at the picture before you share it.
- If such a field can't be covered for sure, for example while the page moves, has a dialog open or has a part that
  doesn't answer, nothing is saved and the agent says why. Some windows, such as a terminal or a large table, don't say
  what their fields are. Then the picture is saved with nothing covered in that window, and the agent is told to look at
  it before it is shared.
- A run saves at most 50.

## Replay
The panel's **Replay** shows a run's desktop actions one picture at a time, after the run, or while the desktop runs
by choosing **Replay** instead of **Live**. It starts at the latest run's last step. **Run** picks another run, named by
its number, when it started and how many steps it has. **Previous step**, **Next step** and the **Step** slider move
through the run, and the line above the picture says which step it is, such as "Step 12 of 38", and what the agent
did. Only the desktop's actions count as steps; commands and file edits are left out. A step with no picture of its
own, such as a wait, shows "No new picture at this step: the screen as last seen."

## What is kept, and for how long
The task keeps a picture before and after each desktop action, and what the model saw when it looked. They are kept
with the task and count toward its storage, and only you can see them. Your administrator decides how many days they
are kept (30 by default). After that, a picture says "This screenshot isn't available any more." The transcript and
its lines stay. A picture the desktop couldn't keep, for example because it was too large or the task's storage was
full, says "This picture couldn't be saved." The run carries on regardless. Deleting the task deletes its pictures with it. The live screen
itself is never recorded.

## What the desktop can reach
The desktop reaches exactly the internet sites any task of yours may reach: the ones your administrator allows. An
application on the desktop gets no other way out. Files the agent saves on the desktop go to the task's workspace,
where the **Files** panel shows them, and downloads go to its `Downloads` folder.
