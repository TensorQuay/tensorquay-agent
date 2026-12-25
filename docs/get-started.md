# Get started

TensorQuay Agent is a self-hosted AI agent server. Each task you give it runs in a sandboxed computer of its own, on a
workspace of files you keep, with a local model or a hosted one. One administrator installs it on a Linux host or a
Mac, and people use it from their browser.

> The install below was run on Linux with the test model, from the published 18.5.2. The whole page hasn't been followed
> yet with a real model, or on a Mac.

## What you need

- A Linux host, or a Mac with Docker Desktop, with Docker Engine 27.4 and Docker Compose 2.31 or newer
  (`docker version` and `docker compose version` show them).
- Python 3.
- A model server with the common chat-completions API, on your machine or hosted, and its key if it needs one. No
  model server yet? The install can start a scripted test model instead, enough to see a task run from start to end.
- Hardware for the model you choose: [Hardware](../deploy/README.md#hardware) has measured figures, from a GPU
  workstation down to CPU only.

## Before you install: three questions

**Will people on other computers use it?** A new installation answers on its own computer only, at
`http://localhost:8080`. For others, you set up a web server with HTTPS in front of it and give the installer that
`https://` address. Each of their browsers must trust its certificate
([HTTPS for people's browsers](admin-guide/README.md#https-for-peoples-browsers)). To try it alone first, start with
`localhost`.

**Does your model server run on this same computer?** Don't answer `localhost` for it: the installation calls it from
a container of its own, where `localhost` is that container.

- On a Mac with Docker Desktop, give `http://host.docker.internal:11434/v1` (11434 is Ollama's port).
- On Linux, give this computer's network address, such as `http://192.0.2.10:11434/v1`, and make the server listen on
  it. Ollama does when it is started with `OLLAMA_HOST=0.0.0.0:11434`, which also opens it to your network.
- With Ollama, raise the model's context to 32,768 tokens before the first task. On a graphics card with less than
  23 GiB it allows 4,096, and the agent then forgets what it was asked
  ([Local models need room](admin-guide/settings-models.md#local-models-need-room)).

**No graphics card?** A local model then takes minutes for each step: a short first task took about 7 minutes in our
measurement. That is the model, not a fault. For helpers or the desktop, use a hosted model
([Running without a GPU](user-guide/tasks.md#running-without-a-gpu)).

## 1. Get a release

Install from a release, not from `main`. Pick the newest tag on the
[releases page](https://github.com/TensorQuay/tensorquay-agent/releases):

```sh
git clone --branch <release tag> https://github.com/TensorQuay/tensorquay-agent.git && cd tensorquay-agent
```

## 2. Install

From release 18.2, one command does it:

```sh
deploy/install.sh
```

It asks where people will open TensorQuay Agent, which model server to use (or none, for the test model), and who the
first administrator is. It then pulls the release's images, the Workstation environment included (`--no-workstation`
keeps Minimal only), writes the installation's files, starts it and creates that administrator; most of its ten minutes
or so is the pull. It never changes an existing installation. `deploy/install.sh --help` lists its options. To run tasks
in microVMs as well as Docker containers (an x86-64 Linux host with KVM), add `--microvms`; on an installation you
already have, `deploy/microvms.sh` adds them. Either checks the computer before changing anything and, when it needs its
one root step, prints that step and stops. Either builds the microVMs' Linux kernel (GPL-2.0) on your computer from
kernel.org's source; we never ship it ([licences](../deploy/firecracker/README.md#8-licences)). New workspaces stay in
Docker containers until an administrator chooses microVMs
([Where tasks run](admin-guide/settings-environments.md#where-tasks-run)). On an earlier release, or to do each step
yourself, follow the [install guide](../deploy/README.md#install) by hand.

## 3. Sign in and run a task

Open the address you gave the install and sign in as the administrator. Check the model route under **Settings ›
Models**, then choose **New task**, write what the agent should do and choose **Send**. The test model does the same short
demonstration whatever you ask; for real answers, add a model server there.

The task first says **Starting…**: its sandbox is being made. On a quiet computer that took 1 to 2 seconds. While Docker
is busy, for example with a download, we saw it take a minute; the page doesn't say why. The install guide's
[first administrator, route and task](../deploy/README.md#first-administrator-route-and-task) has each step.

## Next

- [Add the desktop](../deploy/README.md#adding-desktop-or-workstation-to-an-installation): the installer doesn't bring
  it; two commands do.
- [Forgot the administrator's password, or its address?](admin-guide/settings-people.md#get-back-in-as-the-administrator)
  One command makes a new link.
- [The user guide](user-guide/README.md): tasks, files, workspaces, sharing, channels, the desktop and helpers.
- [The administrator's guide](admin-guide/README.md): people, models, internet access, limits and upgrades.
- [Your first API call](developers/first-api-call.md): start a task from a script.
