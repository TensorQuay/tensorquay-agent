# Frequently asked questions

Short answers, each from the guide section linked with it.

## Installing

**What does it run on?** A Linux host, or a Mac with Docker Desktop, with Docker Engine 27.4 and Docker Compose 2.31 or
newer. Tasks run as Docker containers, or as microVMs on a Linux host with KVM
([Get started](../get-started.md), [Install](../../deploy/README.md#install)).

**Do I need a GPU?** No, but it decides what works well. A small local model on the processor alone runs single, small
tasks slowly; helpers and the desktop need a GPU the model server uses, or a hosted model
([Running without a GPU](../user-guide/tasks.md#running-without-a-gpu), [Hardware](../../deploy/README.md#hardware)).

**Which models can it use?** Any model server with the common chat-completions API, on your machine or hosted: an
administrator adds each as a model route and checks it ([Models](../admin-guide/settings-models.md#models)).

**Ollama runs on the same computer: which address do I give?** Not `localhost`: the stack calls the model server from
its own container, where `localhost` is the container. With Docker Desktop on a Mac, use
`http://host.docker.internal:11434/v1`. On Linux, use this computer's network address with port 11434, and start Ollama
with `OLLAMA_HOST=0.0.0.0:11434` so that it listens there (by default it listens on `127.0.0.1` only, which no container
reaches) ([Install](../../deploy/README.md#1-choose-the-settings),
[Models](../admin-guide/settings-models.md#models)).

**Can people on other computers use it?** Yes, once a web server with HTTPS stands in front of it: a new installation
answers on its own computer only, and each browser must trust that web server's certificate
([HTTPS for people's browsers](../admin-guide/README.md#https-for-peoples-browsers)).

**I'm the administrator and forgot my password.** On the computer it is installed on, in the release's checkout,
`deploy/install.sh --reset-password <your email>` prints a link to choose a new one
([Reset a password](../admin-guide/settings-people.md#reset-a-password)).

**How do I upgrade?** Read the release's notes first, then follow
[Upgrading to a new release](../../deploy/README.md#upgrading-to-a-new-release); the administrator's guide lists what
each upgrade needs ([Upgrading](../admin-guide/README.md#upgrading)).

## Using it

**Does the agent ask before it acts?** No: tasks do not stop for approval, and every tool call runs. The guardrails
are around the agent: its own sandbox, the network allow-list, and keys that stay in the gateway
([What the agent may do](../admin-guide/README.md#what-the-agent-may-do)).

**Can the agent reach the internet?** Only the sites an administrator allows under **Internet access**; anything else
is refused and shown in the task ([Internet access](../admin-guide/settings-internet-access.md#internet-access)).

**Does the agent see my keys?** No. A key for a web service stays in the gateway, which adds it to your tasks' requests
at the network edge; the task never holds it ([Keys for web services](../user-guide/keys.md)).

**Can I share a task?** You share workspaces, not tasks: your tasks, with their messages and the agent's work, stay
yours ([Sharing](../user-guide/sharing.md)).

**Can I undo a delete?** No. A delete is final, with no recycle bin. Deleting a task keeps its workspace and files;
deleting the workspace removes them ([Deleting tasks and workspaces](../admin-guide/README.md#deleting-tasks-and-workspaces)).

**Does the app speak my language?** The app follows your browser's language, and **Language** in the Account menu
changes it. The agent's own answers are not translated ([User guide](../user-guide/README.md)).

## Building on it

**Is there an API?** Yes: everything the web app does goes through the gateway's HTTP API, which a script can call
with a personal API token from **Settings › API tokens** ([Your first API call](../developers/first-api-call.md)).

**Can I add skills from the web app?** Not yet. Skills are folders on the server today; there is no page or API to
upload them ([Writing skills](../developers/skills.md)).

A security problem is reported as [SECURITY.md](../../SECURITY.md) describes, never in public.
