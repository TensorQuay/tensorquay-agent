# Troubleshooting

What the product says when something stands in a task's way, what it means and what to do, by where you see it. Each
answer comes from the guide section linked with it, which has the details.

## Starting a task

| You see | What it means, and what to do |
|---|---|
| "No model routes are available. Ask your administrator to configure one." | The installation has no model route you may use. Ask your administrator. An administrator reads "No model routes are set up yet: add one in Settings › Administration › Models." with **Add a model route** ([Start a task](../user-guide/tasks.md#start-a-task)) |
| "No environments are available. Ask your administrator to configure one." | No environment is ready for tasks. An administrator is pointed to **Settings › Environments** ([Start a task](../user-guide/tasks.md#start-a-task)) |
| "Tasks can't reach the internet: no sites are allowed yet. Ask an administrator to allow sites." | The installation allows no website yet, so a task can't install packages or read a page. An administrator gets **Allow sites**, which opens **Internet access** ([Internet access](../admin-guide/settings-internet-access.md#internet-access)) |
| "In use: your task will wait for it." under the workspace | Another task is working on that workspace. Only one task works on a workspace at a time: your run starts when the other task's run ends ([Workspaces](../user-guide/workspaces.md)) |
| "Starting…" for up to a minute | The task's environment is being made. That takes a second or two on a quiet computer, and longer while Docker is busy, for example downloading an image. Wait: your message goes out by itself ([Follow the work](../user-guide/tasks.md#follow-the-work)) |
| "Starting…" for a long time, then a failed start | On a busy host the container engine can be slow to create a task's environment. `[sandbox] create_budget_seconds` in `gateway.toml` (default 120) is the longest a start may take, retries included ([When tasks are slow to start](../admin-guide/README.md#when-tasks-are-slow-to-start)) |

## While a task works

| You see | What it means, and what to do |
|---|---|
| "This answer has used … of its … minutes" | The agent may work on one message for a limited time, 30 minutes unless your administrator set another. You don't need to do anything: the agent is told at the same moment, and can save its work and say what is left. |
| "This answer reached its time limit." | The agent was stopped. What it has done until then stays. Write to it to go on, for example "go on": it has its full time again. A watcher keeps running, and its next report also starts the agent ([Watchers](../user-guide/watchers-and-task-messages.md#a-task-that-waits-watchers)). Administrators: [Time for one answer](../admin-guide/settings-limits.md#time-for-one-answer). |
| "The agent couldn't reach …" | The agent tried to reach a site that it may not reach. The notice says why: most often the site wasn't on the installation's list of allowed sites. It stays with the task, so you also read it when you open the task later. An administrator finds it under **Settings › Internet access**, **Recently refused**, and can allow it there ([Recently refused](../admin-guide/settings-internet-access.md#recently-refused)) |
| "This workspace went too far over its storage quota" or "The workspace is full. …" | Send a message: ask the agent what can go, and say what it may delete ([Notices in a task](../user-guide/tasks.md#notices-in-a-task)) |
| "Switched to … (… unavailable)" | The model was unavailable, and the agent went on with a fallback model your administrator set up ([Notices in a task](../user-guide/tasks.md#notices-in-a-task)) |
| "The server is running, but this page can't reach it any more. Its certificate may have been renewed: reload the page." | The certificate of the web server in front was replaced, and your browser doesn't know the new one. Choose **Reload the page**; the message you were writing stays. If it comes back again and again, tell an administrator ([HTTPS for people's browsers](../admin-guide/README.md#https-for-peoples-browsers)) |
| "Reconnecting to the task…" | The installation's server restarted. The page carries on by itself once it is back; nothing is lost and you don't need to reload. A step that was waiting for the model starts over ([When the server restarts](../user-guide/tasks.md#when-the-server-restarts)) |
| "The task used a key for … that isn't set up." | The agent called a service you have no key for. Choose **Add a key for …**, add the key, then ask the agent to try again ([Keys for web services](../user-guide/keys.md)) |
| Each step takes minutes | A local model on a computer without a suitable GPU runs on the processor: single small tasks work, slowly; helpers and the desktop don't. Use a computer whose GPU the model server uses, or a hosted model ([Running without a GPU](../user-guide/tasks.md#running-without-a-gpu)) |

## The desktop

| You see | What it means, and what to do |
|---|---|
| "The desktop isn't running. It starts when you send a message." | The desktop runs only while the task's environment is up; the panel shows the replay meanwhile |
| "This desktop is open in four tabs. Close one to watch it here." | A desktop can be watched from up to four tabs |
| "The screen isn't available. Trying again…" | The picture can't reach the panel, which keeps trying. The agent's work isn't affected: it reads the screen inside its environment |
| "Waiting for a free desktop" | Every desktop the installation allows at once is in use; the task starts when one is free, and says how many are ahead |
| "This task's environment has no desktop." | The task's environment has no screen. Choose one with the **Desktop** tool, such as the ready-made **Desktop** environment, in the task's environment picker |

More in [The desktop](../user-guide/desktop.md).

## Channels

| You see | What it means, and what to do |
|---|---|
| "The channel's budget for waking agents is used up" | Woken agents used the channel's tokens for today. Agents are woken again when the day starts again, or sooner if the channel's owner, a lead or an administrator raises the budget (**Raise the budget**) ([Channels](../user-guide/channels.md)) |
| "Waking agents is off" | The channel's budget is 0, so posts wake no agent. Its owner, a lead or an administrator can set one in **Wake budget…** |
| "This channel has ended; it can be read, not added to." | The channel was ended; its log stays readable |

## For administrators

| You see | What it means, and what to do |
|---|---|
| **Status** says "New tasks can't start: …" | Each failing check says what to do: the database, the key store, the environment engine, the agent's image missing, or the agent's image older than the gateway (rebuild it from this release) ([Status](../admin-guide/settings-operations.md#status)) |
| A route's **Check** fails | The verdict says why, and **Details** show what was observed and what the server answered. A local model can take minutes; a check that runs out of time says what to do next ([Check a route](../admin-guide/settings-models.md#check-a-route)) |
| The agent seems to forget what it was asked, on Ollama | The model server gives the model too little context and drops the oldest messages. The route's check asks Ollama and fails below 16,384 tokens, saying how to raise it ([Local models need room](../admin-guide/settings-models.md#local-models-need-room)) |
| A skill is missing from a task | The task's **Context** tab lists it under **Not loaded** with its reason ([Writing skills](../developers/skills.md#checking-a-skill)) |
| The stack doesn't start again after the host ran out of memory | Docker reports `container with given ID already exists`, or an old database process still runs. Follow [After the Docker daemon was killed](../../deploy/README.md#after-the-docker-daemon-was-killed); stop an old database gently first ([When the stack does not come back](../admin-guide/README.md#when-the-stack-does-not-come-back)) |
