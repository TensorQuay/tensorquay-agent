# One-box Docker deployment

The stack runs PostgreSQL, the gateway and the web application. Supply a content-pinned runtime image that
implements the TQA protocol (v1, revision 10 or newer; this version's runtime is revision 19). The gateway image contains only a static binary and runs as UID/GID 1000; its health check
uses that binary's `healthcheck` command. The integration suite uses Toybox only to test image presence, not to run
an agent.

Docker Engine 27.4.0 or newer and Docker Compose 2.31.0 or newer are required (minimum tested versions); check with
`docker version --format '{{.Server.Version}}'` and `docker compose version --short` (on a Mac, these are Docker
Desktop's).
Published runtimes use `name@sha256:<64 lowercase hex digits>`. For a runtime built on the same Docker host,
`runtime.image` also accepts the bare local ID reported by `docker image inspect --format '{{.Id}}' tqa-runtime:base`.
Local IDs are immutable and are never pulled from a registry. A tag by itself remains invalid.
Use Linux containers or Docker Desktop; Python 3 is also required (on a Mac, the first `python3` offers to install
Apple's Command Line Tools: accept it). Real work needs a model endpoint; to try the stack without one, the
release has a scripted test model (`--fake-model`). The integration contract
checks the Engine and Compose versions before creating files, pulling images or starting containers.
The gateway has normal networking for the model endpoint and an internal bridge shared with its sandboxes.
The read-only Docker socket still grants daemon control: the gateway is a trusted control-plane component.
The gateway joins the socket's group (`TQA_DOCKER_GID`), which step 1 and the installer read the same way. Ports bind
to loopback; remote access needs an authenticated TLS reverse proxy and the matching `public_origin`.
The administrator's guide says how people's browsers come to trust it
([HTTPS for people's browsers](../docs/admin-guide/README.md#https-for-peoples-browsers)).

## Hardware

The stack itself (PostgreSQL, the gateway, the web application and the sandboxes) is light; the model is what needs
hardware. Every figure below was measured on 19 Nov 2026 on the reference workstation, with the setup named beside it.

- **Reference workstation:** Intel Core Ultra 7 270K Plus (24 cores), 64 GB of RAM, one NVIDIA GeForce RTX 5090
  (32 GB), Ubuntu 24.04, Docker Engine 29.8. The GPU serves the engine-backed models; the CPU-only figures below
  were taken on the same machine with the model's container capped to fewer cores.
- **On the GPU, the reference:** Qwen3.8 27B (FP8 key-value cache) on the RTX 5090, served by an inference
  engine on the same machine, measured with the CPU runs' three prompts (2,055 prompt tokens by its own count, 200
  out, temperature 0, one request at a time, nothing else on the GPU): the first token after 1.05 s, the prompt at
  about 1,960 tokens/s and the answer at 61 tokens/s, the three runs within 0.5 % of each other. The engine reports
  token counts but no timings, so the prompt's rate is its tokens over the time to the first token.
- **CPU only, the minimum that works:** a small local model, qwen3:4b in Ollama 0.34.4, on CPU alone. Over a
  2,013-token prompt answered with 200 tokens (three runs per cap, Ollama's own counts):

  | Cores and memory given to Ollama | Prompt, tokens/s | Answer, tokens/s | First token after |
  | --- | --- | --- | --- |
  | 4 cores, 8 GB | 69 | 13 | 29 s |
  | 8 cores, 16 GB | 113 to 130 | 19 | 16 to 18 s |
  | 16 cores, 32 GB | 172 to 188 | 26 | 11 to 12 s |

  A small real agent task through the stack (fixing an off-by-one bug in a short Python file, checked by its tests)
  passed on 8 cores and 16 GB, with the model's context at 16,384: 5 steps and 18,792 tokens in 9 minutes.

  What to expect: an agent step re-reads its whole conversation, so a long task's steps slow down as it grows; on 4
  cores a step with a 2,000-token context waits about half a minute before the model's first word. CPU-only suits
  trying the product and short tasks, not a team's daily work.
- **Ollama uses 4 threads by default** on this CPU, whatever cores its container is given: in this measurement 8 and
  16 cores ran no faster than 4 until the model's `num_thread` was set to the core count (`PARAMETER num_thread 8`
  in a Modelfile, then `ollama create`). Set it, and check `n_threads` in Ollama's log.

## Install

**In one command (from 18.2).** From a release's checkout, `deploy/install.sh` asks three things: where people will open
TensorQuay Agent, which model server to use (or none, to try it with the test model), and who the first administrator
is. For a model server on this computer, such as Ollama, don't answer `localhost`: the gateway calls the server from its
own container, where `localhost` is the container. The installer refuses it and says what to give instead:
`http://host.docker.internal:11434/v1` with Docker Desktop on a Mac; on Linux this computer's network address, such as
`http://192.0.2.10:11434/v1`, with the server listening on it (Ollama listens on `127.0.0.1` only unless it is started
with `OLLAMA_HOST=0.0.0.0:11434`). It then pulls the release's images, the Workstation environment included
(`--no-workstation` keeps Minimal only, about 3.3 GB less), writes what steps 1 and 2 below make by hand, starts the
stack, waits until it is ready and creates that administrator. Most of its ten minutes or so is the pull. It never
changes an existing installation: to upgrade one, see [Upgrading to a new release](#upgrading-to-a-new-release).
`deploy/install.sh --help` lists its options: `--yes` with the answers as flags for a scripted install (the
administrator's password only ever from a file), and `--name`, `--network-pool` and `--port` for a second installation
on the host. On an x86-64 Linux host with KVM, `--microvms` also adds microVMs beside Docker once the installation is
ready, as `deploy/microvms.sh` does for an installation you already have
([the microVM guide](firecracker/README.md#beside-docker-both-backends-in-one-installation)); it checks the computer
before writing anything (and prints the one root step if it is missing), and when microVMs then can't be added, the
installation runs with Docker and the installer exits 5 saying how to add them later. The steps below do the same by
hand and remain the reference.

### 0. Pull or build the images

Start from a release: clone the newest tag from the
[Releases page](https://github.com/TensorQuay/tensorquay-agent/releases/latest) (for example
`git clone --branch v18.7.1 https://github.com/TensorQuay/tensorquay-agent.git`), not `main`. Then either pull the
release's prebuilt images or build them yourself; both end with the same three `export` lines for step 1.

**Pull them (from 18.0).** Each release from 18.0 has prebuilt images on the GitHub Container Registry, for amd64 and
arm64 (Apple silicon included), built and checked by the release workflow (`.github/workflows/images.yml`). From the
repository root:

```sh
deploy/pull-images.sh
```

It pulls the release the checkout's tag names (or the one you name: `deploy/pull-images.sh 18.2.0`), pins each image by
the digest the registry gives, tags the runtimes as the build does, so the environments register themselves the same
way, and prints the three `export` lines step 1 needs. `--workstation` and `--desktop` work as for the build below.
It needs no build tools and takes a few minutes. `--fake-model` also pulls the scripted test model, tagged
`tqa-fake-model:local` as the build tags it (releases after 18.2.0; earlier ones build it). Releases before 18.0 have no
prebuilt images. If the registry doesn't answer in time, drops the connection or is briefly unavailable, it says so and
tries that image once more after 10 seconds, as the installer and `deploy/microvms.sh` do with their own pulls (from
18.4.1); any other refusal stops it at once with Docker's words.

**Or build them** on the machine that runs the stack, every image from this checkout's source. From the repository
root:

```sh
deploy/build-images.sh
```

It builds three images from this checkout: the runtime each task runs in (`tqa-runtime:base`, the Minimal environment),
the gateway (`tqa-gateway:local`) and the web app (`tqa-web:local`). At the end it prints the three `export` lines step
1 needs. Add `--workstation` for the Workstation environment (Python with pandas, matplotlib and openpyxl, Node, Go and
a browser; about 3.0 GB, of which the data libraries are about 670 MB, and the longest build), and `--fake-model` for a
scripted test model to try the stack without a model server. Nothing is pushed or published.

The environments register themselves: nobody types an image ID. The runtime images say which environment they are in
their labels, and the script also tags each one by its environment (`tqa-runtime:minimal`, `tqa-runtime:workstation`).
At every start the gateway adds the environment each of those tags names, when the image's label agrees, with the
capabilities its label names: Workstation appears in the picker after the first start that finds it, and becomes the
default environment when nobody has chosen one (no `[[templates]]` in `gateway.toml`, and no environment set up by an
administrator), with no step on the
Environments page. A later build moves the tag, and the gateway's next start moves the environment to it (audited, and
shown on the Environments page); tasks follow at their next session. An image built FROM Workstation carries its labels
but not its tag, so it never replaces Workstation: pick it on the Environments page to make an environment of its own.

**Which image an environment runs.** The tags are the host's, not the installation's: a `tqa-runtime:workstation`
already on this host from another build (an earlier release, another checkout) becomes this installation's
Workstation at its first start, even when this build had no `--workstation`. Before the first task, open
**Settings › Environments** and each environment's page, which shows its image (or, as an administrator,
`GET /api/v1/admin/templates`, each entry's `image`), and compare it with
`docker image inspect --format '{{.Id}}' tqa-runtime:workstation`. To run only this build's images, build with
`--workstation`, or pin each one ([Two or more installations on one host](#two-or-more-installations-on-one-host)).

- **Time.** The first build takes a while: about 20 to 45 minutes on a recent machine, more with `--workstation`.
  Later builds reuse Docker's cache and take a few minutes.
- **Docker Desktop on a Mac with Apple silicon** builds arm64 images natively, which is what the stack runs there,
  `--workstation` included. Tasks run in Docker sandboxes: the microVM backend needs KVM on an x86_64 Linux host, so
  its images (`images/vmm`, the guest kernel) stop with a message on arm64.
- **Resources.** Give Docker at least 8 GB of memory (Docker Desktop: **Settings › Resources**; the Rust builds need
  it). The images and the build cache take about 20 GB, more with `--workstation`. On Docker Desktop that space is
  inside its own disk image, not free space on the Mac, so check the disk limit under **Settings › Resources**.
- **Without a GPU**, a local model runs on the processor: it works, but each step of a task takes minutes, too slow for
  helpers or the desktop (the user guide's [Running without a GPU](../docs/user-guide/tasks.md#running-without-a-gpu)
  section has the figures).
- **Without a model server**, build with `--fake-model` (or pull it: `deploy/pull-images.sh --fake-model`) and use the
  test model as the route. In step 1 set
  `TQA_MODEL_BASE_URL='http://tqa-fake-model:8080/v1'` and `TQA_MODEL='fixture'`, and put any placeholder in the key
  file. After step 3 has started the stack, run it on the stack's control network:
  `docker run -d --restart unless-stopped --name tqa-fake-model --network tqa_control tqa-fake-model:local` (with
  `COMPOSE_PROJECT_NAME` set, the network is `<that name>_control`). It isn't one of the stack's services: the restart
  policy starts it again with Docker, and `docker start tqa-fake-model` does after you have stopped it. It follows a
  fixed script whatever the task says: it creates `hello/README.md` and runs one command. That's enough to see a task
  run end to end, but it's not an assistant.

More environments come from recipes: `deploy/build-environment.sh recipe.toml` adds packages to a built-in and tags the
image `tqa-env:<name>` for the Environments page (the admin guide's Environments section has a recipe and each message).

### 1. Choose the settings

**Is there an installation on this host already?** Then set this one's own names first, before step 2: see
[Two or more installations on one host](#two-or-more-installations-on-one-host). Without them the new one's `up`
replaces or collides with the first.

Keep the provider key in a private, mode 0600 UTF-8 file outside this repository. First paste the three `export` lines
step 0 printed (`TQA_RUNTIME_IMAGE`, `TQA_GATEWAY_IMAGE` and `TQA_WEB_IMAGE`) into the shell. Then set these values in
the same shell; the model URL and model name are placeholders for the operator's actual model server:

```sh
umask 077
export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay"
export TQA_PROVIDER_KEY_FILE="${XDG_CONFIG_HOME:-$HOME/.config}/tensorquay/model-key"
export TQA_MODEL_BASE_URL='https://models.example/v1'
export TQA_MODEL='example-model'
export TQA_MODEL_CONTEXT=32768
export TQA_HTTP_PORT=8080
# The Docker socket the gateway mounts: a rootless daemon's own (docker info lists name=rootless; see Rootless Docker
# below), else the root daemon's /var/run/docker.sock. Then the socket's group as containers see it, which the gateway
# joins: on a Linux host the docker group, whose number differs from host to host.
if docker info --format '{{.SecurityOptions}}' | grep -q 'name=rootless'; then
  export TQA_DOCKER_SOCKET="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/docker.sock"
fi
export TQA_DOCKER_GID="$(docker run --rm --network none \
  --mount "type=bind,source=${TQA_DOCKER_SOCKET:-/var/run/docker.sock},target=/var/run/docker.sock,readonly" \
  tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 \
  stat -c %g /var/run/docker.sock)"
```

- **Images.** Step 0's lines name the gateway and web app by digest (`name@sha256:...`) after a pull and by their
  `:local` tags after a build, and the runtime by its bare local ID (a runtime tag by itself is refused). If that shell
  is closed, run step 0's command again: it prints the lines again.
- **Model endpoint.** `TQA_MODEL_BASE_URL` is called from inside the gateway's container, so `localhost` there is the
  container itself. Use an address the container can reach:
  - a model server on the same Mac (with Docker Desktop): `http://host.docker.internal:<port>/v1`, for example
    `http://host.docker.internal:8000/v1` for a server listening on the Mac's port 8000;
  - on Linux, there is no `host.docker.internal` (unless you add one), and a server listening on `127.0.0.1` can't be
    reached from a container: under rootless Docker a container never reaches the host's loopback. Either make the
    server listen on the host's LAN address (Ollama listens on `127.0.0.1:11434` by default: set
    `OLLAMA_HOST=0.0.0.0:11434`) and use that address, or run it as a container and join it to the stack's control
    network after step 3 (`docker network connect tqa_control <its container>`, or `<COMPOSE_PROJECT_NAME>_control`),
    then use its container name, for example `http://ollama:11434/v1`;
  - a hosted provider: its API base URL.
- **A local model needs room.** Tasks need at least 16,384 tokens of context, and 32,768 works better. Unless told
  otherwise, Ollama gives a model 4,096 when the GPU memory it detects is under 23 GiB (Ollama's log says which it chose
  at start: "vram-based default context"), and it then quietly drops the oldest part of a task's conversation, the
  request first. Before the first task, raise it: on a Mac,
  `launchctl setenv OLLAMA_CONTEXT_LENGTH 32768` and quit and reopen Ollama (or the app's context length setting); on
  Linux, `Environment="OLLAMA_CONTEXT_LENGTH=32768"` in `systemctl edit ollama.service`, then restart it; in a
  container, `-e OLLAMA_CONTEXT_LENGTH=32768`. `ollama ps` shows the model's context under CONTEXT.
  `TQA_MODEL_CONTEXT` is the context the route says the model has (its **Context window**), so tasks compact in
  time: keep it equal to the server's number, or for a hosted provider the model's documented context. The route's **Check** reads
  Ollama's context and fails below 16,384 (see the admin guide's
  [Local models need room](../docs/admin-guide/settings-models.md#local-models-need-room)).
- **The key file.** Create it with the provider's key (after the `umask 077` above, it is private):
  `mkdir -p "$(dirname "$TQA_PROVIDER_KEY_FILE")" && printf '%s\n' 'the-key' > "$TQA_PROVIDER_KEY_FILE"`. It is
  required and must not be empty even for a local server that asks for no key: put any placeholder in it then (for
  example `local`). The route sends it as a bearer token, which such a server ignores.
- **Port.** The gateway publishes `TQA_HTTP_PORT` on the host's loopback only. The browser address, the first
  administrator's page and API clients' `Origin` all use it: `http://localhost:$TQA_HTTP_PORT`.
- **The Docker socket.** The block's last lines set `TQA_DOCKER_GID`, the group of the socket the gateway mounts, and on
  a rootless daemon `TQA_DOCKER_SOCKET` too, as [Rootless Docker](#rootless-docker) explains; the next step writes them
  into the installation. Without the group the gateway can't use the socket and stops at start ("the Docker socket
  refused this process (permission denied): it needs the socket's group (TQA_DOCKER_GID)"); without a rootless
  daemon's socket it gets `/var/run/docker.sock`, the host's root daemon, and stops too ("sandbox configure failed").
- **A second installation on this host** needs its own names too; see
  [Two or more installations on one host](#two-or-more-installations-on-one-host).

### 2. Create the installation

This command refuses to overwrite an existing installation and never prints a secret. It runs the same function as
`deploy/install.sh` (`deploy/tools/install_files.py`), so an installation made by hand and one the installer made are
the same:

```sh
python3 deploy/tools/install_files.py
```

`[sandbox.env]` must set every environment key the runtime image declares (the runtime images declare only `PATH` and
`HOME`, and the values it writes suit both templates: the Workstation image's `go` is in `/usr/local/bin`, and the shell
tool gives each command its private home under the workspace); the backend refuses to let an image add environment the gateway did not choose. When a key is missing, the
gateway log shows `sandbox specification refused` with the keys to add.

The install key is exactly 32 random bytes. The seed is imported transactionally at startup; PostgreSQL holds
authenticated ciphertext. Both files are mounted read-only and checked for mode 0600. Back up the install key
separately from the database. At each startup a seed entry is applied only when its value in the file changed since it
was last imported (the gateway keeps a keyed digest, never the value or a plain hash). So a key rotated in the admin
Secrets page survives restarts, and editing the value in the seed file still wins at the next start. An entry removed
from the file is kept and shown as no longer seeded. So once the gateway has started and the Secrets page lists your
keys, you can remove the entries from the seed file, leaving only its `[secrets]` line: the keys stay in the store, and
only the store and the install key then hold them. Keep the file itself, since the stack mounts it. The original
provider key, seed, install key and environment file stay outside the repository.

The model relay accepts request bodies up to 16 MiB by default, so a run can send screenshots to a vision model. A
smaller `[relay] body_bytes` in `gateway.toml` (1024-16777216) lowers it; the gateway tells each runtime the limit in
its session configuration, and larger requests are refused with `413`.

A route check waits up to a minute, or 2 minutes for a local model (on this computer or the owner's network: a
loopback address, `localhost`, the container host, a single-label name such as a compose service, a `.local` or
`.internal` name, or a private, link-local, Tailscale or unique-local address; or a route without a key); `[relay] local_check_timeout` (1-600 seconds) sets the local limit.

Once a model has begun its answer, the relay lets it pause up to `[relay] idle_timeout` between its parts: 300 seconds
by default (1-900). Some model servers send a tool call whole once its arguments are complete, after minutes of silence;
a shorter limit cuts such an answer, and the gateway's log says "relayed response ended early" with the reason
`relay response idle deadline`. The runtime waits a little longer than 900 seconds itself, so once a model has begun, the
relay is the limit that ends a silent answer. For the model's first word the runtime waits 10 minutes longer than the
route's **First response within**, and a longer `idle_timeout` doesn't change that. A route check and a task's title
request keep at most a minute of silence.

Two more settings are file-only and apply to custom environment templates; the admin guide describes both
([Credential files in an image](../docs/admin-guide/settings-environments.md#credential-files-in-an-image)).
`acknowledged_secret_files` in a `[[templates]]` entry lists credential files that image may carry (absolute paths, at
most 16). `[template_checks]` `max_scan_entries` and `max_scan_bytes` bound the credential-file scan of each template
(160,000 entries and 6 GiB by default); a template past either bound is refused (`image_scan_limit`). A malformed value
in either stops the gateway at start.

A `[[templates]]` entry may also carry `description`, one line (1 to 160 characters) on what the environment is for, shown
where people pick one; an invalid one stops the gateway at start (`description_invalid`). Removing `description` from
the file doesn't clear one: a description set in **Settings › Environments** stays until it is cleared there.

### 3. Start it

Give the container account its files, then fetch the images and start. Pull an image only when it is a registry
reference: images from step 0 (a bare local ID `sha256:...` or a `:local` tag) are already on this host and are never
pulled.

**On rootful Docker, on a computer with more than one account, check who uid 1000 is first.** The gateway's account
in its container is uid 1000, and the `chown` below gives it the installation's keys (`install.key`, `secrets.toml`)
and its storage on this computer too. If `getent passwd 1000` names another person, that person will be able to read
the keys, and you won't without sudo: use [rootless Docker](#rootless-docker) instead. `deploy/install.sh` says this
and stops unless you add `--keys-readable-by-uid-1000`.

```sh
case "$TQA_RUNTIME_IMAGE" in sha256:*) ;; *) docker pull "$TQA_RUNTIME_IMAGE" ;; esac
docker run --rm --network none --user 0:0 \
  --mount "type=bind,source=$TQA_INSTALL_DIR,target=/install" \
  tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 \
  chown -R 1000:1000 /install/storage /install/install.key /install/secrets.toml
case "$(sed -n 's/^TQA_GATEWAY_IMAGE=//p' "$TQA_INSTALL_DIR/compose.env" | tr -d "\"'")" in sha256:*|*:local) ;; *) docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml pull gateway web ;; esac
docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml up -d --no-build --wait
curl -fsS "http://localhost:${TQA_HTTP_PORT:-8080}/readyz" && echo ready
```

`storage.root` uses the same absolute path inside and outside the gateway so Docker can bind-mount the workspace,
runtime state and private token files into sibling sandboxes. Keep the installation on a local filesystem shared
with Docker Desktop (never NFS). The storage directory is private and writable only by the container account. Its
own filesystem is recommended, not required: the stack runs with the storage root anywhere local, as step 2 creates
it. But on Docker, workspace quotas are measured between runs, so a run that fills its workspace fills the storage
root's filesystem; when that is the root or Docker's data filesystem, the host and every container on it run out of
space too. On a host that matters, give the storage root a filesystem of its own.

On a Mac with Docker Desktop, the installation lives on the Mac's disk and reaches the containers through Docker
Desktop's file sharing (VirtioFS), where ownership doesn't behave as on Linux: the `chown` above may not take effect as
it would there. If the gateway then stops at start with a permission error on `install.key` or `secrets.toml`, or
can't write under the storage directory, that's the cause; send its log from `docker compose logs gateway`. On a
single-disk Mac, a separate filesystem for storage isn't practical; for trying the stack, the default location is fine.

## First administrator, route and task

1. **First administrator.** Open `http://localhost:<port>/setup`, with the port from step 1 (`TQA_HTTP_PORT` in
   `$TQA_INSTALL_DIR/compose.env`, 8080 if it isn't there), and create the first administrator with the bootstrap token: `TQA_BOOTSTRAP_TOKEN` in `$TQA_INSTALL_DIR/compose.env`. Creating it signs you in and opens
   **New task**. Only the gateway publishes a port; the page server is reachable only on its internal network.
2. **First route.** Open the menu under your name at the bottom left and choose **Settings**, then **Models** (under
   Administration). It lists the route seeded from `models.toml`: its name is `local`, the page shows it by a display
   name made from its model (for example "Qwen3.8 27b"), and its key is `local` from `secrets.toml`. Choose
   **⋯** on the route's row, then **Check**, then **Run check**, to confirm the gateway reaches the model with that key: it
   sends one short request (a few tokens, up to a minute), and a failing check names the reason. To add another route, choose **Add route**; **Paste key** stores its key as a secret.
   The [administrator's guide](../docs/admin-guide/settings-models.md#models) describes every field.
3. **First task.** Choose **New task**, pick the model, write what the agent should do and choose **Send**. The first
   task starts a sandbox from `TQA_RUNTIME_IMAGE`, so its first reply takes a little longer; the
   [user guide](../docs/user-guide/tasks.md) covers the rest.

For API clients, bootstrap uses `POST /api/v1/auth/bootstrap` with `{email,password,token}`, and login uses
`POST /api/v1/auth/login` with `{email,password}`. Both calls require `Origin: http://localhost:$TQA_HTTP_PORT`.
Then `GET /readyz?detail=1` with that cookie returns database, secret-store, backend-preflight and image-presence
checks plus the network mode. Members receive 403; anonymous requests receive 401. `/metrics` is served only on the
gateway's separate internal listener, never the public port.

Sign-in limit: login allows ten attempts per minute per client address, successful or not; further attempts in that
minute, including the right password, get 429. Failed API tokens have a limit of their own, thirty a minute. Behind an
HTTPS proxy every request comes from the proxy, so everyone would share one limit: name the proxy in `[server]
trusted_proxies` ([HTTPS for people's browsers](../docs/admin-guide/README.md#https-for-peoples-browsers) shows how).
Without that setting, and from any other address, a forwarded-address header counts for nothing (SEC-009).

## Settings and operations

### Upgrading to a new release

Read the release's notes in the [changelog](../CHANGELOG.md) first: a fix or minor release upgrades in place; a major
one names any further steps under [Upgrade notes](#upgrade-notes). From the new release's checkout, in a new terminal
with only `TQA_INSTALL_DIR` set as in step 1:

0. **Check that what runs is what `compose.env` names**, so the backup and the way back start from the truth. Each
   container's image should match its line; if one doesn't (a hand-started image, a tag that moved), set the line to
   what runs. Don't start the gateway or the web app before step 1's backup is made. The first line below names the
   variables that win over `compose.env`: `TQA_INSTALL_DIR`, and perhaps the Docker socket's `TQA_DOCKER_SOCKET` and
   `TQA_DOCKER_GID`. `unset` any other one, such as another installation's `COMPOSE_PROJECT_NAME`:

   ```sh
   env | cut -d= -f1 | grep -E '^(COMPOSE|TQA)_'
   grep -E '^TQA_(GATEWAY|WEB)_IMAGE=' "$TQA_INSTALL_DIR/compose.env"
   docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml images gateway web
   ```

1. **Back up the database, and keep a copy of the two files you are about to change:**

   ```sh
   (
     set -e; umask 077
     compose() { docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml "$@"; }
     backup="$HOME/tensorquay-backup-$(date +%Y%m%d-%H%M%S)"; mkdir "$backup"
     compose exec -T postgres pg_dump -U tqa -d gateway --format=custom > "$backup/gateway.dump"
     compose exec -T postgres pg_restore --file=/dev/null < "$backup/gateway.dump"
     cp "$TQA_INSTALL_DIR/compose.env" "$TQA_INSTALL_DIR/gateway.toml" "$backup/"
     echo "Backup complete and readable: $backup"
   )
   ```

   Go on only when the last line says `Backup complete and readable`, and note the folder it names: the way back needs
   it. The `pg_restore` line reads the whole dump and changes nothing, so a backup cut short, as on a full disk, is
   found here and not on the way back. After an error, run the whole block again: each run makes a folder of its own. If
   `postgres` isn't running, as after a restart of the computer, start the database alone first:
   `docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml start postgres`.

   `compose.env` holds the database password and the bootstrap token: keep the folder as private as the original.

   **This backup is for the way back on this computer.** It can't replace a lost disk or computer: it lacks `install.key`,
   without which nobody can read the keys saved in the database, `secrets.toml` and `models.toml`, and the workspaces'
   files in `storage/`. For that, see
   [Backing up and restoring a whole installation](#backing-up-and-restoring-a-whole-installation).

   The backup holds the database, not the workspaces' files. Make it while no workspace is being copied (by a person, or
   for an agent team's helper): a copy that was still going in the backup counts as failed after a restore, and its
   files are removed, even if it finished later. To be sure, once no copy is going, stop the gateway and the web app for
   the backup with the first line of the first command under **To go back**.
2. **Check out the release and get its images.** First the checkout:

   ```sh
   git fetch --tags && git checkout v<version> && git describe --tags
   ```

   Go on only when the last line names the new release. If the fetch failed, the checkout is still the earlier
   release's, and the steps below would end well and change nothing. Then run `deploy/pull-images.sh <version>` (or
   `deploy/build-images.sh`) with the options the installation was made with (`--workstation`, `--desktop`,
   `--fake-model`), which prints the three `export` lines. An installation that
   `deploy/install.sh` made from 18.4.1 on has Workstation without the option (unless it was made with
   `--no-workstation`, or as a second installation without `--workstation`): give `--workstation`. Without them, the
   Workstation, the Desktop and the test model keep the earlier release's images, which lack what the new
   release's runtime adds, and stop working once a release no longer accepts them.
3. **Point the installation at them:** in `$TQA_INSTALL_DIR/compose.env`, replace the `TQA_GATEWAY_IMAGE` and
   `TQA_WEB_IMAGE` lines with the new values; in `$TQA_INSTALL_DIR/gateway.toml`, set `image` under `[runtime]` to the
   new `TQA_RUNTIME_IMAGE`. Check the file with the new gateway, as the admin guide's
   [Upgrading](../docs/admin-guide/README.md#upgrading) shows.
4. **Start it again** with step 3's last three lines: the `pull` (for registry images), the `up`, and the `readyz`
   check. A release with new database migrations applies them first, which can take minutes on a large installation:
   the `up` waits, and the gateway's log says how many are done, of how many. The check's port is the installation's:
   if `compose.env` sets `TQA_HTTP_PORT`, export it first, so the `curl` asks the right port:

   ```sh
   export TQA_HTTP_PORT="$(sed -n 's/^TQA_HTTP_PORT=//p' "$TQA_INSTALL_DIR/compose.env")"
   ```

   An `up` that ends with `is unhealthy` after about 11 minutes may be a migration still working on a very large
   database: read the release's [upgrade note](#upgrade-notes) before anything else. If the `up` fails, the gateway's
   last log lines say why:

   ```sh
   docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml logs --tail 20 gateway
   ```

**To go back,** to the release you upgraded from, in a new terminal with only `TQA_INSTALL_DIR` set (the first
line of step 0 shows what is set). It has to be a new one: the `export` lines of the upgrade win over the `compose.env`
you put back, and step 5 would start the newer release again. Restore the database before the earlier release starts:
on the newer release's database its gateway stops at once, and its log says "a database migration failed" with "a newer
release made it":

1. Stop the new gateway and web app, so nothing writes to the database while it is restored, and then this
   installation's running sandboxes: one that was started before the backup would give the restored server messages
   written after it. The tasks' files are kept, and each task gets a new sandbox when it goes on:

   ```sh
   docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml stop gateway web
   sandboxes="$(sed -n 's/^TQA_SANDBOX_NETWORK=//p' "$TQA_INSTALL_DIR/compose.env" | tr -d "\"'")"
   sandboxes="${sandboxes:-tqa-sandboxes}"
   for label in "$sandboxes" $(docker network ls --filter "label=tqa.instance=$sandboxes" --format '{{.Name}}'); do
     docker ps -q --filter "label=tqa.instance=$label" | xargs -r docker stop
   done
   ```

   It finds them by this installation's own label, so another installation's sandboxes on the same computer go on.

2. Put the backup's `compose.env` and `gateway.toml` back (the image lines and the runtime image together). Set `backup`
   to the folder that the backup named; copied over the files that are there, they keep the permissions the gateway
   needs:

   ```sh
   backup="$HOME/tensorquay-backup-<date>"
   cp "$backup/compose.env" "$backup/gateway.toml" "$TQA_INSTALL_DIR/"
   ```

   If `gateway.toml` sets `retention_days` under `[workspaces]`, set it to 0 for now: the restore also takes back when
   each workspace was last used, so one in use since the backup could be deleted as unused at the first start. Set it
   again once each workspace you need has been used.
3. Restore the dump into an empty database. A newer gateway may have stored settings an earlier one can't read, so
   the restore comes before the earlier version starts; and a newer release's migrations add tables the dump doesn't
   know, which a restore over them (`pg_restore --clean`) can't drop, leaving the table they hang from as the newer
   gateway left it. So drop the database and create it again first (the gateway is stopped, so nothing is connected).
   Everything since the backup is undone: tasks, messages, sign-ins and passwords changed since then are gone.
   Workspace files aren't in the backup and stay as they are: those of a task made since then are left in the storage
   directory without their task, and a workspace deleted since then is back without its files. Each task's own log
   isn't in the backup either: step 4 moves it aside.

   ```sh
   compose() { docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml "$@"; }
   compose exec -T postgres pg_restore --file=/dev/null < "$backup/gateway.dump" &&
     compose exec -T postgres dropdb -U tqa --if-exists gateway &&
     compose exec -T postgres createdb -U tqa -O tqa gateway &&
     compose exec -T postgres pg_restore -U tqa -d gateway --exit-on-error < "$backup/gateway.dump" &&
     echo "Database restored"
   ```

   The first of these reads the dump once more, so the database is only dropped when there is something to put in its
   place. Go on only when it says `Database restored`. Otherwise leave the gateway stopped, remove the cause, and run
   the whole block again, from its first line.

4. Move the tasks' own logs aside, so that each task goes on from the backup. Each task keeps a log of its own in the
   storage directory, and the log of a task used since the backup is ahead of the restored database: left in place, it
   can make that task refuse every message, or lose one. The folder belongs to the gateway's user, so move it with a
   container, as when the installation was made:

   ```sh
   docker run --rm --network none --user 0:0 \
     --mount "type=bind,source=$TQA_INSTALL_DIR,target=/install" \
     tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 \
     mv /install/storage/runtime-state /install/storage/runtime-state-before-restore
   ```

   The gateway makes the folder again when it starts, and a task writes what it needs there when it starts again;
   besides the logs, only the agents' own screenshots stay behind in the old folder. Once the tasks you need answer
   again, remove it, so that a later way back finds the name free:

   ```sh
   docker run --rm --network none --user 0:0 \
     --mount "type=bind,source=$TQA_INSTALL_DIR,target=/install" \
     tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 \
     rm -rf /install/storage/runtime-state-before-restore
   ```

5. From the earlier release's checkout (`git checkout v<earlier version>`), get its images again as in the upgrade's
   step 2, with the same options: the Workstation, the Desktop and the test model are found by a name that still means
   the newer release's images. The three `export` lines aren't needed here. Start it with the upgrade's step 4 lines.
   Then step 0's last line shows the images that run: both must be the earlier release's. If the `up` fails,
   `docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml logs --tail 20 gateway` says
   why; "a newer release made it" there means the database wasn't restored: go back to step 3.

After the restore, load every page again that was open: until then it can still show what came after the backup, which the
restore took away. A run that was under way when the backup was made may stand as still working; it ends with the next
message to its task. A message that waited behind it stands as "Not sent", with **Send again**: it isn't sent by itself.

**Without restoring the database,** and so without losing anything, only where the newer release's upgrade notes say so: it
must have added no migration. Then leave out steps 3 and 4. A setting the earlier release doesn't know has to go first, or
its gateway doesn't start:

- **From 18.6.7 to 18.6.6, 18.6.5 or 18.6.4, or from any of them to 18.6.3** there is none.
- **From 18.6.3 or later to a release before 18.6.3** it is the section `[server]` in `gateway.toml`, if you named
  a proxy there. Take the whole section out before the earlier gateway starts; with it, that gateway's log says "server:
  unknown field". Without it, everyone who comes through the proxy shares one limit for sign-ins again.
- **From 18.6.2 to 18.6.1** there is none.
- **From 18.6.1 or later to 18.6.0** it is **This model can hear**; with it, that gateway's log says "a stored model route has
  an invalid record". With the gateway stopped, take it out of every model:

```sh
compose() { docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml "$@"; }
compose exec -T postgres psql -U tqa -d gateway -c "UPDATE model_routes SET document = document - 'hearing' WHERE document ? 'hearing'"
```

It answers `UPDATE` and the number of models it changed; `UPDATE 0` is right where no model was set to hear.

#### To go back after an incomplete automatic return

Use this section **instead of the general step 3 above** only when the upgrader reports an unverified
restore. Keep all copies. Stop the gateway and web app and put back the settings as in steps 1 and 2.
Keep them stopped. Use a clean terminal with `TQA_INSTALL_DIR` set. Set `backup` to the verified folder
(`finished` in `.tqa-upgrade.json`) and `project` to `installation.project` in its `backup.json`. Copy
the two `fresh=` and `prior=` lines printed for this attempt. A partial restore may already occupy `fresh`.

Check the earlier Postgres image, volume and cluster against the backup. Check the database names and
IDs against `attempt` in `.tqa-upgrade.json`. The current `gateway` must have ID `original`, `prior` must
be absent, and any existing `fresh` must have the recorded `restored` ID. If unsure, stop here.

```sh
db() {
  docker compose -p "$project" --env-file "$TQA_INSTALL_DIR/compose.env" -f "$backup/docker.yml" \
    exec -T postgres "$@"
}
db psql -X -U tqa -d postgres -c 'SELECT system_identifier FROM pg_control_system(); SELECT datname, oid FROM pg_database;'
```

Only the temporary restore database may be recreated. Read the dump first. Rename both databases in
one transaction only if the restore succeeds.

```sh
suffix=$(basename "$backup" | tr 'TZ-' 'tz_')
[ "${#suffix}" = 29 ] && printf '%s\n' "$suffix" | grep -Eq '^[0-9]{8}t[0-9]{6}z_[0-9a-f]{12}$' &&
  [ "$fresh" = "gateway_restore_$suffix" ] && [ "$prior" = "gateway_before_$suffix" ] &&
  db pg_restore --file=/dev/null < "$backup/gateway.dump" &&
  db dropdb -U tqa --if-exists "$fresh" &&
  db createdb -U tqa -O tqa "$fresh" &&
  db pg_restore -U tqa -d "$fresh" --exit-on-error < "$backup/gateway.dump" &&
  db psql -X -v ON_ERROR_STOP=1 -U tqa -d postgres -c \
    "BEGIN; ALTER DATABASE gateway RENAME TO $prior; ALTER DATABASE $fresh RENAME TO gateway; COMMIT;"
```

Stop on any error. If the outcome is uncertain, check the database IDs again before doing anything else.
After commit, verify that `prior` holds the original database. End this installation's task sandboxes.
Follow steps 4 and 5 with the reserved `attempt.state` directory for the logs. Check readiness and send a
message in an existing task. Keep the backup and the earlier database until you have checked your work.

### Backing up and restoring a whole installation

The backup before an upgrade brings an installation back on the same computer. For a lost disk or a new computer you need
more: the database, the installation's own files, its key, and the storage folder with the workspaces.

- **Stop the installation for it.** The database alone can be saved while people work. The storage folder can't: files
  change while they are copied, and a microVM's disk copied while it runs may be damaged. Tasks go on afterwards; one that
  was in the middle of a step starts that step again. Plan for the time the copy takes: the first line of the block says how
  big the folder is.
- **Keep the key apart.** `install.key` opens every key and password saved in the database. Whoever has both the backup and
  that file can read them all, so the block puts it into a folder of its own: keep that one somewhere else, and don't lose it.
  Without it the installation doesn't start again: Docker refuses to start the gateway while the file is missing, and with
  any other key the gateway stops and its log says `secret store is unavailable`. The backup also
  holds the database's password (`compose.env`), the keys of the first setup (`secrets.toml`) and the certificate authority
  for web keys (`storage/host-ca`): keep it private too.
- **What it leaves out:** the images, which the release brings again, the microVMs' root filesystems (`storage/images`),
  which the gateway builds again, and the installation's skills, which stand in a folder of their own ([Skills](#skills)): copy
  that one too. With skills, put `-f deploy/compose/skills.yml` after `-f deploy/compose/docker.yml` in each `compose()` line.

From the checkout of the release that is installed, in a new terminal with only `TQA_INSTALL_DIR` set. The storage folder is
the one in `compose.env` (`TQA_STORAGE_ROOT`), wherever it is. First stop everything that writes:

```sh
compose() { docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml "$@"; }
setting() { sed -n "s/^$1=//p" "$TQA_INSTALL_DIR/compose.env" | tr -d "\"'"; }
storage="$(setting TQA_STORAGE_ROOT)"; sandboxes="$(setting TQA_SANDBOX_NETWORK)"; sandboxes="${sandboxes:-tqa-sandboxes}"
runtime="$(sed -n '/^\[runtime\]/,/^\[/s/^image *= *"\(.*\)"/\1/p' "$TQA_INSTALL_DIR/gateway.toml")"
docker run --rm --network none --user 0:0 --entrypoint du --mount "type=bind,source=$storage,target=/storage,readonly" \
  "$runtime" -sh --exclude=/storage/images /storage
compose stop gateway web
for label in "$sandboxes" $(docker network ls --filter "label=tqa.instance=$sandboxes" --format '{{.Name}}'); do
  docker ps -q --filter "label=tqa.instance=$label" | xargs -r docker stop
done
```

Then make the backup, in the same terminal. `where` is where it goes: choose a disk with room, best another one.

```sh
where="$HOME"
(
  set -e; umask 077
  backup="$where/tensorquay-full-$(date +%Y%m%d-%H%M%S)"; mkdir "$backup" "$backup-key"
  compose exec -T postgres pg_dump -U tqa -d gateway --format=custom > "$backup/gateway.dump"
  compose exec -T postgres pg_restore --file=/dev/null < "$backup/gateway.dump"
  docker run --rm --network none --user 0:0 --entrypoint sh \
    --mount "type=bind,source=$TQA_INSTALL_DIR,target=/install,readonly" \
    --mount "type=bind,source=$storage,target=/storage,readonly" \
    --mount "type=bind,source=$backup,target=/backup" --mount "type=bind,source=$backup-key,target=/key" \
    "$runtime" -c 'set -e; umask 077; cd /install
      cat compose.env > /backup/compose.env; cat gateway.toml > /backup/gateway.toml
      cat models.toml > /backup/models.toml; cat secrets.toml > /backup/secrets.toml; cat install.key > /key/install.key
      tar --create --sparse --numeric-owner --exclude=./images --file=/backup/storage.tar -C /storage .
      tar --list --file=/backup/storage.tar > /dev/null
      chown "$(stat -c %u:%g /backup)" /backup/* /key/*'
  git describe --tags > "$backup/release.txt"
  (cd "$backup" && sha256sum gateway.dump compose.env gateway.toml models.toml secrets.toml storage.tar release.txt > SHA256SUMS)
  test "$(wc -c < "$backup-key/install.key")" -eq 32
  echo "Full backup complete: $backup, and its key: $backup-key"
)
```

Go on only when the last line says `Full backup complete`. Then start the installation again:

```sh
compose up -d --no-build --wait
```

#### Restoring it

On the new computer, install Docker as for a new installation, and check out the release that `release.txt` in the backup
names. Get its images with `deploy/pull-images.sh` and the options the installation was made with (its `export` lines aren't
needed); where microVMs ran beside Docker, add `--microvms`, and do the one root step of
[the microVM guide](firecracker/README.md#2-host-setup-the-one-root-action). Set the two
folders of the backup, and where the installation shall stand, a folder that doesn't exist yet:

```sh
backup="$HOME/tensorquay-full-<date>"
key="$HOME/tensorquay-full-<date>-key"
export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay"
(
  set -e; umask 077
  (cd "$backup" && sha256sum --check --quiet SHA256SUMS)
  mkdir -p "$(dirname "$TQA_INSTALL_DIR")"; mkdir "$TQA_INSTALL_DIR" "$TQA_INSTALL_DIR/storage"
  cp "$backup"/compose.env "$backup"/gateway.toml "$backup"/models.toml "$backup"/secrets.toml "$key/install.key" "$TQA_INSTALL_DIR/"
  chmod 644 "$TQA_INSTALL_DIR/gateway.toml" "$TQA_INSTALL_DIR/models.toml"
  old="$(sed -n 's/^TQA_STORAGE_ROOT=//p' "$backup/compose.env" | tr -d "\"'")"
  sed -i -e "s|^TQA_INSTALL_DIR=.*|TQA_INSTALL_DIR=$TQA_INSTALL_DIR|" \
    -e "s|^TQA_STORAGE_ROOT=.*|TQA_STORAGE_ROOT=$TQA_INSTALL_DIR/storage|" "$TQA_INSTALL_DIR/compose.env"
  sed -i "s|\"$old|\"$TQA_INSTALL_DIR/storage|g" "$TQA_INSTALL_DIR/gateway.toml"
  grep -nE '^TQA_(DOCKER_SOCKET|DOCKER_GID|HTTP_PORT)=' "$TQA_INSTALL_DIR/compose.env" || true
  grep -nE '^(public_origin|root|image)' "$TQA_INSTALL_DIR/gateway.toml"
  echo "Files in place: $TQA_INSTALL_DIR"
)
```

Read the lines it prints. The Docker socket and its group are this computer's, not the old one's
([Rootless Docker](#rootless-docker)): correct them in `compose.env` if they differ, and `public_origin` in `gateway.toml` if
people will use another address. Then the storage folder and the database, and the start:

```sh
compose() { docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml "$@"; }
runtime="$(sed -n '/^\[runtime\]/,/^\[/s/^image *= *"\(.*\)"/\1/p' "$TQA_INSTALL_DIR/gateway.toml")"
docker run --rm --network none --user 0:0 --entrypoint sh \
  --mount "type=bind,source=$TQA_INSTALL_DIR,target=/install" --mount "type=bind,source=$backup,target=/backup,readonly" \
  "$runtime" -c 'set -e
    tar --extract --sparse --numeric-owner --same-permissions --file=/backup/storage.tar -C /install/storage
    chown 1000:1000 /install/storage /install/install.key /install/secrets.toml' &&
  compose up -d --no-build --wait postgres &&
  compose exec -T postgres dropdb -U tqa --if-exists gateway &&
  compose exec -T postgres createdb -U tqa -O tqa gateway &&
  compose exec -T postgres pg_restore -U tqa -d gateway --exit-on-error < "$backup/gateway.dump" &&
  compose up -d --no-build --wait &&
  echo "Restored"
```

Go on only when it says `Restored`. Sign in, open a task you know and write to it. Its environment starts anew, with its
files. A task in a microVM has to wait until its environment's root filesystem is built again, a minute or a few for each;
Settings › Environments › Where tasks run says when they are ready.

This was tried on one computer, with Docker and microVMs side by side: the installation removed with its folder and its
database, and brought back into another folder. A restore on a second computer, and one with the skills overlay, haven't been tried yet.

### Adding Desktop or Workstation to an installation

An installation that runs already takes a further environment without being installed again: pull its image, then
restart the gateway, which registers the environment at its start. Run this from the checkout of the release that is
installed. The first line names the installation's folder: change it if yours isn't the default one, which
`deploy/install.sh` printed as "Created …".

```sh
export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay"
deploy/pull-images.sh --desktop
docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml restart gateway
```

`--desktop` brings Workstation too; for Workstation alone, give `--workstation`. To build the image instead of pulling
it, run `deploy/build-images.sh` with the same option. The restart takes some seconds: open pages reconnect by
themselves, and a task that is working goes on. Then **Desktop** stands in the environment picker of a new task and in
**Settings › Environments**. The images' tags are the host's: with more than one installation here, read
[Two or more installations on one host](#two-or-more-installations-on-one-host) first.

### Two or more installations on one host

Each installation needs its own directory, Compose project, gateway container name, sandbox network, port and
sandbox network pool; otherwise the second one's `up` replaces or collides with the first. Before step 2, set for
example:

```sh
export TQA_INSTALL_DIR="${XDG_DATA_HOME:-$HOME/.local/share}/tensorquay-staging"
export COMPOSE_PROJECT_NAME=tensorquay-staging
export TQA_GATEWAY_CONTAINER=tqa-gateway-staging
export TQA_SANDBOX_NETWORK=tqa-sandboxes-staging
export TQA_HTTP_PORT=8081
```

Step 2 writes them into `compose.env` (which every `docker compose --env-file` command reads) and `gateway.toml`
(`[sandbox] gateway_container` and `network`, and `public_origin`). Step 2 checks the names it copied: it prints the
ones `compose.env` sets besides the defaults, so a stray variable from the shell shows up there.

The second installation's sandbox network pool is required, not optional: both default to `10.213.0.0/16`, and a
gateway refuses to start on a pool that overlaps another installation's networks. After step 2 and before step 3,
append one that nothing else uses, then check it against the host's routes as in [Sandbox networks](#sandbox-networks):

```sh
printf '[sandbox.network_pool]\ncidr = "10.214.0.0/16"\nprefix = 29\n' >> "$TQA_INSTALL_DIR/gateway.toml"
```

Images are the host's, not an installation's. So `deploy/install.sh` with `--name` (a second installation) pulls the
Workstation environment only when given `--workstation` or `--desktop`, where a first installation gets it by default:
pulling it moves `tqa-runtime:workstation`, which the installations already here take as their Workstation at their
next start. `deploy/build-images.sh`, from whichever checkout, moves
`tqa-gateway:local`, `tqa-web:local`, `tqa-runtime:base` and the environment tags (`tqa-runtime:minimal`,
`tqa-runtime:workstation`) to its own build. An installation whose `compose.env` names a `:local` tag runs the newest
build at its next `up`, and every gateway on the host moves its built-in environments to what the environment tags
name at its next start. To keep an installation on its own images, pin each by ID. In step 1, take the gateway and
web app by ID as the runtime line does:

```sh
export TQA_GATEWAY_IMAGE="$(docker image inspect --format '{{.Id}}' tqa-gateway:local)"
export TQA_WEB_IMAGE="$(docker image inspect --format '{{.Id}}' tqa-web:local)"
```

and after step 2, name the built-in environments' images in `gateway.toml` (a built-in named there is that image, its
label still checked, never what its tag names later; only the built-ins `minimal`, `workstation`, `data` and
`desktop`, by ID only, or the gateway stops at start):

```sh
printf '[runtime.builtin_images]\nminimal = "%s"\nworkstation = "%s"\n' \
  "$(docker image inspect --format '{{.Id}}' tqa-runtime:minimal)" \
  "$(docker image inspect --format '{{.Id}}' tqa-runtime:workstation)" >> "$TQA_INSTALL_DIR/gateway.toml"
```

An ID pins an image only while the image is kept. With Docker's containerd image store (`docker info` shows
`io.containerd.snapshotter.v1`), an image whose last tag moves to a newer build is deleted, its ID with it: the next
build would take away the runtime this installation runs (`/readyz?detail=1` then reports `image_present` false,
while the plain `/readyz` still answers 200). So give each pinned image a tag of the installation's own before
another build, for example:

```sh
for image in gateway:local web:local runtime:minimal runtime:workstation; do
  docker tag "tqa-$image" "tqa-staging-${image%%:*}:${image#*:}"
done
```

After a build, start the new images: `docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f
deploy/compose/docker.yml up -d --no-build --wait --force-recreate gateway web` (step 3's `up` alone may leave the
gateway on its old image), then check `/readyz?detail=1` as an administrator, as in
[First administrator, route and task](#first-administrator-route-and-task).

### Sandbox networks

Every sandbox gets its own internal network, with no route out, created when the sandbox starts and removed with
it. The gateway container (`[sandbox] gateway_container`, the compose `container_name`) joins each of these networks
under the name `gateway` and is the only peer a sandbox can reach, so sandboxes cannot reach each other. Their subnets
come from a dedicated pool, by default `10.213.0.0/16` split into `/29`s (8192 subnets; each sandbox uses 5 addresses
of 8). The pool must hold at least twice `sandbox.max_live` subnets; the gateway refuses to start otherwise.

Pick a pool that nothing else on the host uses. The gateway refuses to start if the pool overlaps another Docker
network or one of its own routes, and logs the conflict; `deploy/install.sh` and `deploy/microvms.sh` then print it,
with the Docker network's name when it is one. It cannot see the host's routes from its container, so check those once
when you install, and again if the host's networks change. Give the pool after `python3 -`: the default
`10.213.0.0/16`, or your `[sandbox.network_pool]` cidr:

```sh
python3 - 10.213.0.0/16 <<'PY'
import ipaddress, subprocess, sys
pool = ipaddress.ip_network(sys.argv[1])  # the pool, given after `python3 -`
routes = subprocess.run(['ip', '-4', 'route'], capture_output=True, text=True, check=True).stdout
for line in routes.splitlines():
    destination = line.split()[0]
    if destination != 'default' and ipaddress.ip_network(destination, strict=False).overlaps(pool):
        raise SystemExit('the sandbox network pool overlaps the host route: ' + line)
print('the sandbox network pool overlaps no host route')
PY
```

On a Mac, `ip` doesn't exist, so the check above fails. Docker Desktop's containers and networks live in its own
Linux VM, so the Mac's routes meet the pool only through a VPN that routes private addresses: check with
`netstat -rn -f inet | grep '^10\.213'` instead, with your pool's first part in place of `10\.213` (nothing printed
means no overlap).

To use another pool, set it in `gateway.toml`:

```toml
[sandbox.network_pool]
cidr = "10.213.0.0/16"   # private IPv4 (RFC 1918 or 100.64.0.0/10), at most a /8
prefix = 29              # each sandbox's subnet, 24 through 29
```

If the pool ever runs out (only leaked networks can cause that, since it is sized to twice `max_live`), new sandboxes
wait in the queue, the gateway logs an error once, and `tqa_sandbox_network_pool_exhausted_total` counts it; a sweep
that runs every five minutes, and at once in that case, removes networks whose sandbox is gone. `[sandbox]
sweep_seconds` (default 300, 10 through 3600) sets that period, and with it how soon a stray container or network is
found and reported.

Upgrading from a version where sandboxes shared one network: at start the gateway retires sandboxes still on the
shared network, and their runs resume in new, isolated sandboxes. Before starting the new version, add
`gateway_container` under `[sandbox]` in `gateway.toml`, set to the gateway's container name (`tqa-gateway` unless
`TQA_GATEWAY_CONTAINER` in `compose.env` changes it); without it the gateway stops at start with an error naming the
key. If your hosts run other stacks, give each one its own `[sandbox.network_pool]` that overlaps no other network
(the gateway refuses a pool that does, and logs the conflict). The development mode with the gateway on the host
(`network_mode = "dev_host_gateway"`) still uses one shared network and gives no isolation between sandboxes.

### Log level

The gateway logs JSON at `info` (its chattier dependencies only warn), on standard output; its commands run by hand
(`check`, `reset-link`, `reset-password`, `rotate-host-ca`) write theirs to standard error, so their output is only
their answer. To diagnose, set `TQA_LOG` in `compose.env` to
a `RUST_LOG`-style filter and recreate the gateway, for example `TQA_LOG=info,tqa_gateway::relay=debug` for the model
relay. Unset or empty keeps the default. An invalid filter, or one over 1024 bytes, stops the gateway at start rather
than logging at another level. Raise only the part you need, as above: a global `debug` also enables dependency
logging (the HTTP client and server), which is verbose and has not been reviewed for what it prints. Turn it off again
when done.

### Rootless Docker

A rootless daemon is supported with the same hardening: sandboxes keep a read-only root, no capabilities,
`no-new-privileges`, the built-in seccomp profile and their own PID namespace. Point Compose at the daemon's socket
and give the gateway the socket's group as containers see it, which differs from the host's number. Set both before
creating the installation ([step 2](#2-create-the-installation)), which writes them into `compose.env`:

```sh
export TQA_DOCKER_SOCKET="${XDG_RUNTIME_DIR:-/run/user/$(id -u)}/docker.sock"
export TQA_DOCKER_GID="$(docker run --rm --network none \
  --mount "type=bind,source=$TQA_DOCKER_SOCKET,target=/var/run/docker.sock,readonly" \
  tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 \
  stat -c %g /var/run/docker.sock)"
```

Always change ownership from a container, as above: the host user is UID 0 inside containers, and the container
account 1000 is a subordinate host ID. Run the gateway only in its container. A gateway started directly on the host
cannot hand the runtime token to that account, so it refuses to create sandboxes.

#### After the Docker daemon was killed

If the daemon is killed (the kernel's OOM killer, or `systemd-oomd` ending the user's Docker service), its containerd
shims die with it but the containers' own processes can survive. The daemon no longer knows them, and their runc state
stays under the daemon's run directory (`$XDG_RUNTIME_DIR/docker/runtime-runc/moby` when rootless). When the daemon
restarts and starts one of those containers again, runc refuses it:

```text
runc create failed: container with given ID already exists
```

The stack then stays down. A database container can be worse: the old postgres may still run on the same data volume
beside the new one, which risks the data.

1. See what was left, read-only: `python3 deploy/tools/docker_orphans.py check`. It lists each runc state whose
   container Docker does not report running as `orphan` (its process still runs) or `stale`, and exits 1 if there is
   any. A container Docker reports running is never listed.
2. If an orphan is a database on a volume a running container also uses, stop the running stack
   (`docker compose stop`) before anything else. Then stop the orphan yourself with a fast shutdown, `kill -INT <pid>`
   (the pid `check` printed), and wait for it to exit: `clean` sends SIGTERM, which postgres treats as a smart shutdown
   that waits for its clients, and kills it after 30 s. Check the database (`pg_amcheck --all` from a container on the
   volume) and restore it from your latest dump if the check reports corruption.
3. Remove the rest: `python3 deploy/tools/docker_orphans.py clean --yes` stops each orphan gracefully (SIGTERM, then
   SIGKILL after 30 s) and deletes the states, checking again just before each one; `--exclude ID` leaves one alone.
   A line `failed ...: still running` means the process did not exit in time: run `check` again after a minute and
   `clean --yes` once more.
4. Start the stack again: `docker compose up -d --force-recreate`.

Keep the daemon out of reach of the OOM killer where the host allows it, and watch for a stack that did not come back:
`docker compose ps --status exited` lists its stopped containers.

### Skills

An install tier of read-only skills is optional. Set `[skills] root` in `gateway.toml` to an absolute host directory,
put the same path in `TQA_SKILLS_ROOT` in `compose.env`, and add the overlay to every Compose command:
`-f deploy/compose/docker.yml -f deploy/compose/skills.yml`. The overlay binds the directory into the gateway at the
same path, read-only, because the engine binds a sandbox's mounts by host path. Each user's own tier needs nothing: it
lives under the storage root.

- **Keep it separate.** The directory must not be, contain, or sit inside `TQA_INSTALL_DIR` or the storage root. The
  gateway refuses overlaps it can see, but it sees the install files at their container paths, so only you can keep
  the install directory out of the tree.
- **Readable by the container account 1000.** Sandboxes read the tree as that account. On a rootless daemon it is a
  subordinate host ID, so a tree readable only by the host user appears empty inside sandboxes. Change ownership
  from a container, as for storage (replace `/srv/tqa-skills` with your path):
  `docker run --rm --network none --user 0:0 --mount type=bind,source=/srv/tqa-skills,target=/skills tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 chown -R 1000:1000 /skills`.
- **Upgrade by hand.** `deploy/upgrade.sh` doesn't upgrade an installation with the overlay: it says so and changes
  nothing. Follow [Upgrading to a new release](#upgrading-to-a-new-release), and put `-f deploy/compose/skills.yml` after
  `-f deploy/compose/docker.yml` in every command, also in the lines that define `compose()` and on the way back. Without
  the overlay the gateway can't see the folder and doesn't start; its log says `skills.root must be an existing directory`.

To stop the installation:

```sh
docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml down
```

Ordinary shutdown retains database and workspace data. Startup reconciles owned sandboxes and resumes durable
queued actions. Removing volumes is appropriate only when intentionally discarding that installation's data.
`down` stops the containers Compose made. It leaves the tasks' sandboxes, the test model (`--fake-model`) and the
network they share, which Compose then reports as still in use; the next `up` uses them again. To remove an
installation for good, see [Removing an installation](#removing-an-installation).

Every start-up step that fails is logged at ERROR with the step's name and cause before the gateway exits, so an exit
is never silent. With `backend = "firecracker"`, a busy container engine may answer one of the backend's start-up
calls late: its container creates (the start-up probes) are bounded at 60 seconds each, as on Docker, its other calls
by `io_timeout`. The gateway retries the backend's connect, waiting 1, 2, 4, 8 and then 10 seconds between attempts,
within `[sandbox] startup_budget_seconds` (default 80, at least 60): each attempt's calls are cut to what is left of
it, and no attempt starts after it. Any other failure (a preflight refusal, for one) stops start-up at once. The
default ends before a `docker compose up --wait` of 120 seconds, so a gateway that can't start says why while its
container is still starting; an engine that never answered in time is named in plain words: start the gateway again
when the host is less busy.

The database's migrations come first, and have no bound on their total: on a busy disk, or after an upgrade of a
large installation, they can take minutes. Every quarter of `io_timeout` the gateway looks: the log says how many are
done, of how many, when that number moved ("database migrations done so far"), and every `io_timeout` that one is
still working, with the migration in work by its `version` and `description`. Only a start that makes no progress for
three `io_timeout`s (30 seconds by default), for example because another session holds the database's tables and
does nothing, ends with "a start-up step timed out" and the step `database migrations`; its line before that, "the
database migrations made no progress", names the migration in work the same way. A next start goes on where it
stopped. The image's health check has a 10-minute start
period for this, so `docker compose up --wait` waits until the gateway serves, for about 11 minutes; migrations that
take longer go on after it gave up, as the [upgrade notes](#upgrade-notes) say for 18.7.0. A stop (`docker compose stop`)
during the migrations ends the start at once.

Under host I/O pressure, database commits can take several seconds. A runtime link waits for one frame's journal
append for up to `io_timeout` per attempt and three of them in all, so the link survives a slow commit. It closes with
`store_unavailable` only when the database stays unavailable, and the runtime then redials and resends from its
write-ahead log. A heartbeat's workspace lease renewal that fails the same way is tried again on the next heartbeat
while at least half the lease remains. Each case logs a WARN line naming the operation (`journal_append` or
`lease_renewal`).

### When the database stops

Docker starts the database, the gateway and web again by themselves when they stop, waiting a little longer each time,
and after a restart of the computer (when Docker itself starts with it); a stop by hand (`docker compose stop` or
`down`, and also `docker stop` or `docker kill`) is for good, until the guide's `up`. Each keeps at most 50 MB of log.
While the database is gone, a page that can't go on without it says so in the words of the gateway's answer, a `503
store_unavailable` whose `"reason"` is `unreachable` (the gateway can't reach it), `disk_full` (it said its disk is full
in the last 10 minutes), `newer_database` (a newer release migrated it) or `slow` (it runs, but ended a statement in the
last 10 seconds because it took too long). A page says it after about 5 seconds, the
pool's wait (`io_timeout`); plain `/readyz` answers 503 within 1 second. The gateway's log has one warning when it
began, at most one every 10 minutes after that, and one line when it works again; never the database's own text.

To see why, read the database's own log:

```sh
docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml logs --tail 20 postgres
```

- **"No space left on device"**: free space on the disk that holds the database's volume (`docker volume inspect` on
  the installation's `postgres` volume names its mountpoint). The database then starts again by itself within a
  minute or two, and the pages follow: an open task by itself, any other page on Try again.
- **It doesn't start again**, or was stopped by hand: start it with the guide's own line, as in step 3:

  ```sh
  docker compose --env-file "$TQA_INSTALL_DIR/compose.env" -f deploy/compose/docker.yml up -d --no-build --wait
  ```

- **`newer_database`**: start that newer release again, or restore the backup made before the upgrade, as "To go back"
  under [Upgrading to a new release](#upgrading-to-a-new-release) says.

Of what the installation had saved, nothing is lost: PostgreSQL refuses a change it can't write rather than keep part
of it. A message or change sent while the database was gone was refused with those words; send it again once the page
is back.

The gateway can't read the host's free space, so it can't warn before the disk is full: have your monitoring watch the
disk that holds the database's volume, beside the storage root's.

### Removing an installation

This removes one installation for good: its containers, its database, its sandboxes and their networks, and then its
folder. Everything in it is lost: every task and workspace, the database, and the installation's keys. Back up the
database first, with step 1 of [Upgrading to a new release](#upgrading-to-a-new-release), if any of it may be
needed again. The dump alone can't bring the installation back: the keys saved in its database are encrypted with
`install.key`, which step 4 deletes. To be able to come back, also copy install.key, secrets.toml and models.toml from
the folder, privately; and the dump doesn't hold the workspaces' files: copy storage/ if they matter, or make a
[whole backup](#backing-up-and-restoring-a-whole-installation) first. What stays: the
images, which other installations on this host may use ([Removing the images](#removing-the-images)), and your backups:
keep them safe, or delete them yourself.

The commands below find everything by Docker's labels, never by its name: an installation made by hand can have
names of its own. Paste each block into the same shell; each one stops itself when something isn't as it should be,
before it removes anything.

1. List the installations on this host: the Compose project (the name to use below), the gateway, its state, and
   the file that names its folder:

   ```sh
   docker ps -a --filter label=com.docker.compose.service=gateway --format '{{.Label "com.docker.compose.project"}}\t{{.Names}}\t{{.State}}\t{{.Label "com.docker.compose.project.environment_file"}}'
   ```

2. Set the project name (`tqa` without `--name`, else the name `--name` gave) and check it. The check reads the
   installation's gateway, its folder (from the gateway's label: exactly one absolute path, never `/`), the label of
   its sandboxes and its storage folder, and says what it found. A storage folder outside the installation's folder
   (`TQA_STORAGE_ROOT` in `compose.env`) is never removed here: it is named, and it is yours to remove:

   ```sh
   TQA_NAME=tqa
   tqa_stop() { echo "$1: nothing removed." >&2; TQA_GATEWAY= TQA_INSTALL_DIR= TQA_SANDBOXES=; return 1; }
   tqa_check() {
     TQA_GATEWAY= TQA_INSTALL_DIR= TQA_SANDBOXES=
     gateway=$(docker ps -aq --filter "label=com.docker.compose.project=$TQA_NAME" --filter label=com.docker.compose.service=gateway)
     [ -n "$gateway" ] || { tqa_stop "No gateway of an installation named $TQA_NAME"; return 1; }
     env_file=$(docker inspect -f '{{index .Config.Labels "com.docker.compose.project.environment_file"}}' "$gateway") || { tqa_stop "No gateway of an installation named $TQA_NAME"; return 1; }
     case "$env_file" in /?*/*) ;; *) tqa_stop "The gateway names no single folder ($env_file)"; return 1 ;; esac
     case "$env_file" in *,*) tqa_stop "The gateway names more than one file"; return 1 ;; esac
     sandboxes=$(docker network ls --filter "label=com.docker.compose.project=$TQA_NAME" --filter label=com.docker.compose.network=sandboxes --format '{{.Label "tqa.instance"}}')
     case "$sandboxes" in ""|*[!A-Za-z0-9_.-]*) tqa_stop "No single sandbox network of $TQA_NAME"; return 1 ;; esac
     storage=$(docker inspect -f '{{range .Mounts}}{{if and (eq .Source .Destination) (ne .Destination "/var/run/docker.sock")}}{{println .Source}}{{end}}{{end}}' "$gateway")
     case "$storage" in /?*) ;; *) tqa_stop "The gateway names no single storage folder"; return 1 ;; esac
     [ "$(printf '%s\n' "$storage" | wc -l)" -eq 1 ] || { tqa_stop "The gateway names more than one storage folder"; return 1; }
     TQA_GATEWAY=$gateway TQA_INSTALL_DIR=$(dirname "$env_file") TQA_SANDBOXES=$sandboxes
     echo "$TQA_NAME: gateway $TQA_GATEWAY, folder $TQA_INSTALL_DIR, sandboxes $TQA_SANDBOXES"
     case "$storage" in "$TQA_INSTALL_DIR/storage") ;; *) echo "Its storage folder $storage stays: it is yours to remove, once its workspaces aren't needed." ;; esac
   }
   tqa_check
   ```

3. Remove its containers, database and networks, and its `storage/` (which belongs to the containers' users, so it
   goes through a container, as in the restore). The gateway goes first: while it runs, it can start a removed
   sandbox again. Last, it lists what is left in the folder. It uses what step 2 found, so if it stops part way (a
   network still in use, say), fix what it says and paste the same block again in the same shell:

   ```sh
   (
     set -eu
     : "${TQA_GATEWAY:?run step 2 first}" "${TQA_INSTALL_DIR:?run step 2 first}" "${TQA_SANDBOXES:?run step 2 first}"
     docker rm -f "$TQA_GATEWAY"
     docker ps -aq --filter "network=${TQA_NAME}_control" --filter name=tqa-fake-model | xargs -r docker rm -f
     for tqa_label in "$TQA_SANDBOXES" $(docker network ls --filter "label=tqa.instance=$TQA_SANDBOXES" --format '{{.Name}}'); do
       docker ps -aq --filter "label=tqa.instance=$tqa_label" | xargs -r docker rm -f
     done
     docker compose -p "$TQA_NAME" down --volumes
     docker network ls -q --filter "label=tqa.instance=$TQA_SANDBOXES" | xargs -r docker network rm
     docker run --rm --network none --user 0:0 --mount "type=bind,source=${TQA_INSTALL_DIR:?},target=/install" \
       tianon/toybox:0.8.14@sha256:8fe8776eca4b6dabdee10f3522ae0ab9c51dbac70aaff9dfd377eac548f8e7f7 rm -rf /install/storage
     ls -A "$TQA_INSTALL_DIR"
   )
   ```

4. Read that list. If the folder holds only the installation's files (`compose.env`, `gateway.toml`,
   `secrets.toml`, `install.key` and such), remove it; if it holds anything else of yours, move that out first. This
   never removes a folder that is your home folder or holds it (`/`, `/home`, a link to it), compared by their real
   paths:

   ```sh
   tqa_dir=$(realpath -e -- "${TQA_INSTALL_DIR:-/}") && tqa_home=$(realpath -e -- "$HOME") || tqa_dir=/
   tqa_dir="${tqa_dir%/}/"
   case "$tqa_home/" in "$tqa_dir"*) echo "Not removing ${TQA_INSTALL_DIR:-a folder without a name}: it is or holds your home folder. Remove what is the installation's by hand." >&2 ;; *) rm -rf "${TQA_INSTALL_DIR:?}" ;; esac
   ```

In a new shell after a removal that stopped part way, step 2 finds no gateway once it is gone. Then set the three
names it printed by hand (`TQA_GATEWAY`, `TQA_INSTALL_DIR`, `TQA_SANDBOXES`, with `TQA_NAME`) and paste steps 3 and
4 again.

A microVM sandbox is labelled with its network's name. Beside Docker sandboxes the gateway makes that network itself
(the sandbox network's name with `-vm`, or the name `[firecracker] network` gives it) and gives it the sandboxes'
label, so step 3 finds those sandboxes through it. One exception: beside Docker sandboxes with `[firecracker]
gateway_address` set, the microVM network is one of your own and carries no label. Remove its sandboxes before step
3, with `docker ps -aq --filter label=tqa.instance=NETWORK | xargs -r docker rm -f` (`NETWORK` as `[firecracker]
network` names it); the network stays yours.

### Images an upgrade leaves

An upgrade removes nothing: the release before keeps its images, several GB, so that you can go back to it. Remove old
ones by hand, by their IDs (`docker image rm`), once you won't go back, and look first at what is still named: keep the
images in `compose.env`, the ones in `gateway.toml`, and those of the environments under **Settings**, **Environments**
(an environment's **Advanced** shows its image). Docker keeps only an image that a container uses, and an environment's
image has none between tasks: once it is gone, the next task in that environment can't start. On an installation with
microVMs, each environment's image also has its VM disk image, in `images` under the storage root; an old image's disk
stays there too.

### Removing the images

After the last installation on this host is removed, its images still take several GB, and `docker image prune` leaves
them, because they have names. This removes the images this product pulled or built, by their names, and no other. It
stops while an installation is still here: Docker itself only keeps an image that a container uses, and an
environment's image has none between tasks, so removing it would break the next task.

```sh
(
  here=$(docker network ls --filter label=tqa.instance --format '{{.Name}}')
  if [ -n "$here" ]; then
    echo "An installation is still here ($(echo $here)): its images stay." >&2
  else
    docker images --format '{{.Repository}}:{{.Tag}}' \
      | grep -E '^(ghcr\.io/tensorquay/tensorquay-agent-[a-z-]+|tqa-(runtime|gateway|web|fake-model|vmm)):[^<]' \
      | xargs -r docker image rm
  fi
)
```

Not removed: environments you built yourself (`tqa-env:…`), and two general images the installation also used, the
database's (`postgres`) and a small helper (`tianon/toybox`), which other software on this host may use.

## Upgrade notes

### 18.7.1: an agent that has nothing to say, and nothing lost when an environment can't start
No migration and no new setting.

- **What is new in the agent comes with a task's next environment:** the empty answer, the waits for a model server, the word
  before its time is up, and the note on pictures. A task that is awake during the upgrade goes on as before until then: an
  agent that says nothing still ends its run as failed there.
- **An environment you built yourself has none of that until you build it again** from this version's images: set
  `runtime.image` to this version's runtime image and rebuild each custom template from it, on microVM installs with its root
  filesystem.
- **On microVMs, the first message to a task after the upgrade can wait a few minutes,** while its environment's root
  filesystem is built again from the new image. It goes by itself.
- **A program of yours that reads an event stream** gets an event named `alive` at least every 15 seconds, where a comment was:
  pass over it. A `stream_keepalive` above 15 in `gateway.toml` counts as 15 now.
- **What is new about failed starts works at once** for watchers, agent teams and channels, also in tasks that are open.
  Load the pages again that were open during the upgrade: until then they don't say that something waits.
- **Right after the upgrade an agent may tell you something from before it.** A watcher's reports that were lost in the
  last 24 hours because an environment didn't start are taken up now, each once, unless the watcher was stopped since.
  The time is `idempotency_hours` under `[limits]` in `gateway.toml`, if you changed it.
- **If you set `[relay] idle_timeout` above 660 seconds (900 for a local model)** because a model is silent for long before
  it begins: that no longer covers the wait for its first word, which now ends 10 minutes after the route's **First response
  within** (11 minutes in all, or 15 for a local model, unless you changed it). Raise that setting instead.
- **After a restore from a backup** a task whose watcher ran in a microVM is told by itself once the environments are
  built; nobody has to write to it any more. A message that waited at the backup can still say **Not sent**: press
  **Send again**.
- **To go back to 18.7.0** you need no restore. A run that ended without words in 18.7.1 then stands in the task as an empty
  answer, and on a route with the Chat Completions protocol some model servers refuse a message that carries one. If a task
  is refused after the way back, choose **Go back to before this message** on the message before that run.
- **In 18.7.0 a report that still waits for an environment is not tried again.** After going back, write to such a task,
  for example: "Your environment was renewed. Start your watchers again." A helper that couldn't start would start there
  without its brief: have its lead start it again.

### Going back to an earlier point of a task (18.7.0)
Back up the database first, as the general steps do: migrations 0120 to 0124 change it, so **to go back to 18.6 you need
that backup**. Nothing needs setting.

- **The server is away a little longer than usual:** migration 0123 reads every stored event once. Five million of them (1.8 GB)
  took 20 seconds on our test computer, half a million a few. With more than a hundred million, or on a slow disk, give
  `deploy/upgrade.sh` more time: `--start-timeout 3600`. Else it may take the start for failed after 15 minutes, and with
  `--yes` it then goes back by itself. To see how many you have:
  `SELECT reltuples::bigint FROM pg_class WHERE relname = 'events'`.
- **Upgrading such a database by hand,** with the general steps and without `deploy/upgrade.sh`: the gateway's container
  counts as starting for 10 minutes and is then asked for one minute more. If migration 0123 takes longer,
  `docker compose up -d --no-build --wait` ends after about 11 minutes with an error that names the gateway's container
  and says `is unhealthy`, while the migration goes on. Nothing has failed. Look at the gateway's log with step 4's
  `logs --tail 20 gateway` line: as long as it says "a database migration is still working", with `version` 123, every
  10 seconds, the migration works. Don't stop the gateway and don't go back: after a stop the migration begins again at
  the next start, and a restore would undo an upgrade that is going well. Wait until step 4's `readyz` check answers. The
  container then turns healthy by itself, and the web app is already running, so nothing needs starting again.

- With the backup restored, the tasks are as they were before the upgrade. A part of a task that was left out since is in
  again: the agent gets it with the next message, also the one a provider had refused.
- Leaving a part out needs this version's runtime (protocol revision 19). Set `runtime.image` to this version's runtime image
  and rebuild each custom template from it, on microVM installs with its root filesystem. Until then a task whose
  person left something out answers that its environment is too old; every other task goes on as before.
- Leaving a part out in a task whose environment still runs from 18.6 ends that environment: the task gets a new environment
  with the next message. A watcher in it stops; the task says so, and the agent is told and can start it again.
- If the computer or Docker was restarted together with the upgrade, a run that was at work in a microVM may have stopped,
  and its message may stand as not sent: press **Send again**.
- Reload pages that were open during the upgrade: until then they don't show what is left out, nor a watcher's
  reports that wait.
- Watchers: after a run whose content the model's server refused, their reports wait instead of starting the next one. A run of
  an older environment doesn't say what kind of failure it was: its reports go on as before.

### Files and pictures in an answer, and environments that stay asleep (18.7.0)
No migration of its own and no new setting; the way back needs the backup because of the part above.

- **On microVMs, the first message to a task after the upgrade can wait a few minutes.** Its environment's root filesystem
  is built again from the new image first. The task says that it waits, and Settings › Environments › Where tasks run says
  when each one is ready.
- **On microVMs, load every page again that was open during the upgrade.** From this release on a page that is only left
  open starts no sleeping environment. One of 18.6 goes on doing so, and keeps it from its rest, until it is loaded again.
- **The agent can save its screen as a picture, and is told that its answer shows files, from a task's next environment
  on.** A task that is awake goes on without both until its environment has rested or was started again. An environment you
  built yourself has them once you rebuild it from this version's image.
- **An open web page preview on a microVM stops once the environment is asleep** and says so; Reload wakes it. Before, the page's
  own questions kept starting it.

### 18.6.7: what a team's helper waits for, and watchers that an administrator's Stop ended
No migration. If you come from a release before 18.6.6, read the notes below too.

- **Most of it works at once.** Load the pages again that were open during the upgrade: until then they show the earlier words.
- **A Python watcher's plain `print`, and what the agent is told when it starts a watcher,** come with a task's next environment.
  A watcher that runs during the upgrade goes on in the environment it has.
- **To go back to 18.6.6** you need no restore: see "Without restoring the database" under
  [Upgrading to a new release](#upgrading-to-a-new-release).

### 18.6.6: a task in a microVM is not switched to a Desktop
No migration, no new setting. If you come from a release before 18.6.5, read the notes below too.

- **It works at once,** also for tasks that are open; no task needs a new environment for it. Load the pages again that were
  open during the upgrade: until then they show the earlier words.
- **If a task in a microVM was switched to a Desktop and no longer answers,** choose another environment for it, such as
  Workstation, and send your message again. Its files and its conversation are all there. For a Desktop, start a new task
  with a new workspace: it runs in Docker by itself, where your installation runs Docker too.
- **To go back to 18.6.5** you need no restore: see "Without restoring the database" under
  [Upgrading to a new release](#upgrading-to-a-new-release). There, such a task can be switched to a Desktop again.

### 18.6.5: what a run changed, also with thousands of files, and much that is mended
No migration, no new setting. If you come from a release before 18.6.4, read the notes below too.

- **Load every page again that was open during the upgrade.** A page of 18.6.4 that is left open goes on
  working, but it can say "This panel could not be displayed" when a run ends; loading it again helps.
- **Most of it works at once,** also for tasks that are open: the lists of changed files, a waiting message that stays on the
  page, and pages that load after a pause.
- **Part of it is in the environment:** among it the safer library for the Desktop's reading of the screen, that a run no longer
  ends when, after two lost connections to the model, the reply has to be asked for again, and that a search goes through one
  person's notes at a time. A task gets this with its next environment; the note on 18.6.4 below says when that is.
- **Changes that an earlier release couldn't record stay unknown.** The page then says nothing of files for that run, where
  it said "No files changed". The next run's list may name that run's files too. The files themselves are all there.
- **To go back to 18.6.4** you need no restore: see "Without restoring the database" under
  [Upgrading to a new release](#upgrading-to-a-new-release).

### 18.6.4: a stuck long task goes on
No migration, no new setting. If you come from a release before 18.6.3, read the notes below too.

- **If a long task no longer answers on 18.6.3, because its environment ends again at each start,** write to it once more
  after the upgrade. It goes on in a new environment, with everything it had. This concerns only tasks whose first message is
  longer than 8 KiB, about 8,000 letters, also those that began on an earlier release.
- **What is new is in the environment.** A task that works now gets it with its next one: once the present one has gone to
  sleep and you write again. Until then it can still get stuck, and is helped the same way. A task whose watcher runs never
  goes to sleep; the note on 18.6.2 below says how it gets a new environment. One you built yourself has it once you have
  built it again from this release's images.
- **To go back to 18.6.3** you need no restore: see "Without restoring the database" under
  [Upgrading to a new release](#upgrading-to-a-new-release). But long tasks can get stuck again there, and one that 18.6.4
  has helped may stand still until you upgrade again. Nothing of it is lost.

### 18.6.3: name your HTTPS proxy, and look through your channels' members once
No migration, and one new setting. If you come from a release before 18.6.2, read its note below too.

- **If people reach the server through an HTTPS proxy,** name the proxy in `[server] trusted_proxies`; the [administrator's
  guide](../docs/admin-guide/README.md#https-for-peoples-browsers) shows how. Until then one person's wrong passwords can keep
  everyone out for a minute, as before.
- **Agents that are already in a channel keep their role,** also where their person only reads it. Look through **Members** of
  your channels once. An agent added from now on can do no more than its person.
- **What is new for long tasks is in the environment.** A task gets it with its next one: once the present one has gone to
  sleep and you write again. A task whose watcher runs never goes to sleep; the note on 18.6.2 below says how it gets a new
  environment. One you built yourself has it once you have built it again from this release's images.
- **If a program of yours uses the API,** these refusals answer with another code: `429 messages_waiting` (it was `busy`), `409
  workspace_copy_failed` (it was `workspace_not_ready`), `409 model_gone` (it was `403 forbidden`) and `413 body_too_large`
  for a message that is too long (it was `400 invalid_frame`).
- **To go back to 18.6.2** you need no restore: see "Without restoring the database" under
  [Upgrading to a new release](#upgrading-to-a-new-release). Three things to know:
  1. If you named a proxy in `gateway.toml`, take the section `[server]` out first, or the earlier gateway doesn't start.
  2. Environments of 18.6.3 that still run go on working with the earlier gateway. Agents that became **Reads only** in a
     channel stay so.
  3. A task whose first message is too long for its model stands still again until the next upgrade: 18.6.3 sends such a
     message with its middle left out, 18.6.2 sends it whole, and the model's server refuses it. Nothing of the task is lost.

### 18.6.2: a task remembers all your messages once its environment is new
No migration, no new setting. The new gateway's own fixes hold for every task from its first start on: a very long
message is never answered twice, and a model server's answer goes on without the key it was asked with.

What keeps a long task from forgetting a message is in its environment. A task gets it with its next environment: once
the present one has gone to sleep (after 10 idle minutes, if you haven't changed that) and you write again. With its
first run there the task also gets back, in the file where it looks up what was summarised, the messages that an earlier
version had lost or that a full disk had kept out. An environment you built yourself has it once you have built it again
from this release's images.

- **A task whose watcher runs never goes to sleep, so it stays on its old environment and may go on forgetting**, for
  days. The same holds, for as long as it lasts, for a task that is kept on and a Desktop that somebody has taken over.
  An administrator finds the watching ones in **Settings › Sandboxes**, marked "Runs while it watches". While such a task
  isn't working, choose **Stop now** in its row's ⋯ menu. The task isn't told, and its watchers don't start again by
  themselves: write to it, for example "Your environment was renewed. Start your watchers again." What a watcher held
  only in memory, such as a password you typed for it, it asks for again.
- **Answers stored before the upgrade stay as they are.** Some model servers repeat the key in their answer, mostly when they
  refuse it. If a task's page shows one, change that key; deleting the task removes the stored answer too.
- **To go back to 18.6.1** you need no restore: see "Without restoring the database" under
  [Upgrading to a new release](#upgrading-to-a-new-release). Environments of 18.6.2 that still run go on working with
  the earlier gateway. The file with the summarised turns is plain text: 18.6.1 leaves in it what 18.6.2 put back, the
  agent can still read it, and later summaries are added below. But a message can be lost again from then on, as before,
  and a very long one be answered twice. Upgrading again puts back what was lost meanwhile, once.

### The Git relay, `git_push`, Git credentials, `repositories` and `git_url` are removed (ADR-0037 §7)
Back up the database first: migration 0088 removes data and can't be undone.

- **`[git_push]` in `gateway.toml` stops the start**, naming the fix: move its `ca_file` to `[egress] ca_file`, which
  is read the same way, and delete `[git_push]`. A `[[profiles]]` entry with `repositories`, or with `git_push` in its
  `tools`, stops the start too: delete the key.
- **Git credentials:** migration 0088 removes those an earlier start already copied into keys, with their sealed
  values. At the first start after it, the gateway copies any not yet copied (an install upgrading from before the
  copy existed loses none) and removes each original once its key is saved. One whose address isn't a web address
  can't become a key: it is kept, unused, and **Settings › Status** counts it; its owner adds the key under **Keys** by
  hand.
- **API:** the Git credentials' routes (`/api/v1/git/credentials`, `/reads`) are gone (`404`); a profile write with
  `repositories`, or a workspace create with `git_url`, is `400 invalid_request` naming the field (reason `removed`),
  never ignored; a workspace's read no longer has `source_url`. A workspace an earlier release made from a git URL is
  still cloned by its first environment.
- Tasks clone and push with plain `git` and a key for the git host under **Keys**.

### Host keys need this version's runtime image
A task's keys for web addresses (ADR-0037) reach its runtime with the message that starts each run, and the
certificate authority its sandbox trusts for them with the task's configuration. Only this version's runtime can take
them. Protocol revision 10 stays the floor, so environments built before this version keep working, without keys: a
task whose sender has keys says "This environment is too old to use your keys" and runs on without them. To use keys,
set `runtime.image` to this version's runtime image, rebuild each custom template from it, and on microVM installs also
rebuild each template's root filesystem, as in the notes below.

### The ready environments register themselves
At its first start on this version the gateway adds the environments the install built, from the images on the engine
host: Workstation when `deploy/build-images.sh --workstation` built it, and later Data. It needs this version's
images, which say which environment they are and carry the tag the script gives them (`tqa-runtime:workstation`); an
image built before this version says nothing and is left alone. Run `deploy/build-images.sh --workstation` again to get
Workstation in the picker. Minimal keeps coming from `runtime.image`, as before. On an install where nobody chose a
default (no `[[templates]]`, and no administrator has changed environments), Workstation also becomes the default once
its checks pass; otherwise the default stays as it was. On microVM installs that needs Workstation's own rootfs
(`images/rootfs/build_rootfs.py` for its image); until it is built, Minimal stays the default and new tasks start on it.
A later change of `runtime.image` never moves it back to Minimal.

- Nothing you made changes: an environment an administrator made keeps its name, and so does a `[[templates]]` entry in
  `gateway.toml`, even one an administrator deleted; the built-in of that name is then not added.
- A built-in an administrator deletes stays deleted, whatever is built later. To bring it back, add it on the
  Environments page from its image.
- The gateway never pulls, and it never waits for the engine to start: if the engine doesn't answer, the environments
  stay as they were, the log says so once at WARN ("built-in environments not refreshed"), and the gateway tries again
  in the background, after 5 s and then three times as long each time up to 2 minutes, until the engine answers; the
  log says so once more when it does.

### A cut model reply has its own failure; protocol revision 10 is the floor
A model reply that stops at its output limit while the task still has output budget left used to fail as a spent
budget. The cause is usually a model server's own context or max tokens (Ollama and LM Studio set small defaults) or
the route's Max output. Such a reply now fails as `reply_cut`, and the task says so in plain words: "The model's reply
was cut off at its output limit. Raise Max output on the route, or the model server's context or max tokens." A reply
that really spends the task's output budget still fails as before. A cut tool call is never run.

**Rebuild every environment from this release's images.** Protocol revision 10 is now the floor, so a revision 9
runtime is refused before it links (`runtime_too_old`, and its environment is retired): it can't read a task history
that holds the new failure. Set `runtime.image` to this version's runtime image, rebuild each custom template from it,
and on microVM installs also rebuild each template's root filesystem, as in the notes below.

### Each environment has its own size
An environment (template) now sets its own CPUs (in steps of 0.5), memory, processes and the disk of a workspace
created for it, within the installation's `[sandbox.ceiling]` in `gateway.toml` (defaults: 8 CPUs, 16 GiB, 4096
processes, 100 GiB). An environment without its own size gets `[sandbox]` `cpu_millicores`, `memory_bytes` and
`pids`, and `[workspaces] quota_bytes` for a new workspace, as before. At the first start:

- the Limits page's **CPU**, **Memory** and **Processes** overrides, if any, move into every environment without a
  size of its own; each environment changed and each override removed is audited. A CPU value rounds up to a half
  CPU (1.2 becomes 1.5);
- a size above the ceiling (an override above 8 CPUs, 16 GiB or 4096 processes, with the default ceiling) is lowered
  to it, logged as a warning, and the environment is marked "lowered" in **Settings → Environments** until an
  administrator saves it. Tasks then get less than before: to keep such an override, raise `[sandbox.ceiling]` before
  upgrading. The same happens at any later start after the ceiling is lowered, and raising it again gives a
  lowered size back (up to the new ceiling) while the environment is still marked;
- an override moved into an environment from `[[templates]]` stays when that entry next changes, unless the entry
  names that size itself: copy the size into the entry to keep it in the file;
- an environment's memory below 256 MiB rises to 256 MiB;
- existing workspaces keep the installation's default disk; a new one gets its environment's.

Start-up stops when a `[[templates]]` entry, or a `[sandbox]`/`[workspaces]` default, is above the ceiling.

Admission still counts environments, not their size, so size the host for the worst case: host memory at least
`max_live` × the ceiling's memory on Docker, and `max_live` × (the ceiling's memory + `[firecracker]
vmm_overhead_bytes`) on microVM installs. With the default ceiling of 16 GiB that is a lot: on a smaller host, lower
`[sandbox.ceiling] memory_mib` (and `cpus`) to what it can give every environment at once.

### Project repositories are a shared profile's switch (removed since; see above)
Working on a project's repository (starting a workspace from a `git_url`, and the agent's `git_push`) is now a shared
agent profile's **repositories** switch, which only administrators set. At the first start:

- a shared profile that listed `git_push` among its tools gets the switch on, and the change is audited;
- a personal profile that listed it loses it: personal profiles can't have the switch;
- tasks already made keep what they had: their profile copy gets the switch when it listed `git_push` or listed no
  tools at all;
- a `[[profiles]]` entry in `gateway.toml` whose `tools` name `git_push` stops start-up, naming the key: remove it
  from `tools` and set `repositories = true` on the entry instead.

A task made without a profile is unchanged: it can still push to its workspace's repository. The switch is a feature
setting for shared profiles, not a security boundary. A task made from a profile without the switch can't push: the
gateway refuses it, whatever the task's tools. Creating a workspace from a `git_url` now needs `profile`, naming a
profile with the switch.

### Approvals and per-call permissions are removed (ADR-0035)
Runs no longer stop to ask for approval. The guardrails are the sandbox, the credentials the gateway keeps out of it,
and the [Internet access](../docs/admin-guide/settings-internet-access.md#internet-access) allow-list, which the agent is now told
about. This version:

- **stops at start-up** when `gateway.toml` still has `[permissions]`, `[sandbox] park_after_seconds`, `policy` or
  `rules` in a `[[profiles]]` entry, or `class` in a `[[connectors]]` or `[[mcp.servers]]` entry. The message names
  the key; delete it and start again.
- at its first start, removes stored approvals and session grants, the **Park a waiting run after** limit, the
  profiles' policy and rules, the connectors' class, and the workspaces' push setting. A shared profile or connector
  changed this way gets a settings-audit entry.
- ends a run that was waiting for an approval as failed, with "approvals were removed; send a message to continue":
  one parked for it, or one still asking. A message sent to that task starts a new run. Any messages waiting behind
  the run are dropped; they show as dropped and can be sent again.
- lets a run push a branch to a writable workspace's source repository without approval or branch rules. The Git host's
  own rules decide, and its refusal reaches the agent.
- removes `POST /api/v1/conversations/{id}/permissions/{request_id}`, the profile fields `policy` and `rules`, the
  connector field `class`, the workspace field `push`, the limit `sandbox.park_after_seconds`, and the run status
  `waiting`.

**Rebuild every environment from this release's images.** Every runtime built for candidate 7 or earlier must go, not
only the old revisions. Set `runtime.image` to this version's runtime image, rebuild each custom template from it, and on
microVM installs also rebuild each template's root filesystem, as in the note below. Protocol revision 9 is now the
floor, so a revision 8 runtime is refused before it links (`runtime_too_old`, and its environment is retired). A
candidate 7 runtime also says revision 9, so the floor does not stop it: it links, and the first time it sends an
approval or park frame the gateway refuses it, closes its link and stores nothing; it is refused again on each
reconnect, so that run makes no progress. The gateway's log shows a closed runtime link with the code `forbidden`. A
rebuilt environment is the only fix.

### Channels need this version's runtime image (2026-09-28)
Channels need no `gateway.toml` setting. Their agent tools (`channel_post`, `channel_read`, `channel_wait` and
`task_claim`) are in the runtime, and the protocol revision did not change for them, so the gateway still accepts a
runtime image from before channels: a run in a channel member's conversation then starts without the tools, and with no
error. After the upgrade, set `runtime.image` to this version's runtime image. Rebuild each custom template from that
image too, since a template keeps the runtime binary of the base it was built on. On microVM installs, rebuild each
template's root filesystem as in the note below.

### Route keys pasted into `key_ref` (security)

A route's `key_ref` (the route form's **Secret** field) names a secret in the secret store, `secrets/<name>`. Earlier
versions also accepted anything else there, so a provider key pasted into it was saved in plain text in the database.
The gateway now refuses such a value everywhere (the admin API, `models.toml` and start-up; `key_ref_not_reference`)
and, at its first start after the upgrade, in one transaction:

- removes every pasted key from the stored routes, and every cached admin response that held one;
- logs an ERROR naming each route, never the key;
- leaves those routes out of use (other routes drop them from their fallbacks) and shows them in the admin page as
  needing their key again.

**Rotate every key that was pasted into a route:** with the provider, issue a new key, store it as a secret (or
with the route form's **Paste key**), point the route at it, then revoke the old key. The old key sat in plain text in
the database, and so possibly in its backups and dumps; removing it from the live database does not remove those
copies. A `models.toml` that has a key in `key_ref` stops the gateway at start until it names a secret instead.

### microVM installs: rebuild every template's root filesystem (2026-09-27)
On installs that run tasks in microVMs (`backend = "firecracker"`), this version needs a new root filesystem for every
template. Two changes make the old ones unusable:

- the rootfs manifest is schema 2: it records the image's policy inputs (its environment key names and declared
  volumes), and a schema 1 rootfs is refused at create with "the rootfs was built by an older builder; rebuild it
  (images/rootfs)";
- protocol revision 8 raises the runtime floor, so a rootfs carrying an older runtime is refused (`runtime_too_old`).

After installing the new images (gateway, runtime and VM host), follow `deploy/firecracker/README.md`: build the guest
kernel if its pins changed, then, for each template image, remove its old `<storage.root>/images/<image id>/` directory
(the builder never overwrites one) and run `images/rootfs/build_rootfs.py` with the new VM host image. Until a template
has its new rootfs, tasks cannot start in it: the Environments page shows it refused with the rootfs reason, and the
readiness detail reports `image_present: false` for the default template. Existing workspaces and conversations are kept.

## Integration contract

Build once, then run the ignored test explicitly. It uses random private files and credentials, an isolated Compose
project and a synthetic model route, checks administrator readiness, then removes its containers, networks and volume.

```sh
docker build -f images/gateway/Dockerfile -t tqa-gateway:local .
docker build --build-arg SOURCE_DATE_EPOCH=0 -f images/web/Dockerfile -t tqa-web:local .
TQA_DOCKER_TESTS=1 cargo nextest run -p tqa-gateway --test compose --run-ignored all
```

The test fails when selected without `TQA_DOCKER_TESTS=1`, and without `TQA_GATEWAY_IMAGE` and `TQA_WEB_IMAGE`
naming the images under test (a stack never falls back to a bare tag: the engine is shared).
The builder and separately deployed server images are pinned by digest; `scratch` is the
empty final filesystem, not a mutable registry image.

The harness reports failed commands with the last 40 stderr lines and redacts its generated database password and
bootstrap token. It attempts every cleanup and preserves the first failure. Its diagnostics and version preflight
can be tested without Docker:

```sh
python3 -m unittest discover -s deploy/tests -p 'test_*.py' -v
```

The web image is reproducible: the build identity is a digest of the web sources and every copied file carries the
`SOURCE_DATE_EPOCH` timestamp, so two builds of the same source differ only in the files where Next.js writes fresh
per-build secrets (`.next/prerender-manifest.json` and `.next/server/server-reference-manifest.*`), which are never pinned.
`python3 deploy/tests/compare_images.py IMAGE_A IMAGE_B` compares two builds file by file and ignores exactly those.

## Full-stack browser demo

The test-only `demo.yml` overlay adds a scripted model on the control network. The demo uses the real runtime
to write `hello/README.md` and run a shell command. Install the web package's pinned dependencies and Chromium
before running the contract:

```sh
docker build --target base -f images/runtime/Dockerfile -t tqa-runtime:base .
docker build --target workstation -f images/runtime/Dockerfile -t tqa-runtime:workstation .
docker build -f images/fake-model/Dockerfile -t tqa-fake-model:local .
docker build -f images/gateway/Dockerfile -t tqa-gateway:local .
docker build --build-arg SOURCE_DATE_EPOCH=0 -f images/web/Dockerfile -t tqa-web:local .
(cd web && corepack pnpm install --frozen-lockfile && corepack pnpm exec playwright install chromium)
TQA_DOCKER_TESTS=1 TQA_WORKSTATION_IMAGE=<your Workstation build, its ID or a tag of yours> python3 deploy/tests/demo.py
```

The driver resolves both runtime images to immutable local image IDs and configures Workstation as the default
template alongside Minimal. Every stack driver requires each `TQA_*_IMAGE` it runs (gateway, web, runtime, fake model,
Workstation, and the VM host on microVMs) and refuses to start without it, never falling back to a bare tag such as
`tqa-gateway:local` or `tqa-runtime:base`, which on a shared engine may be another member's or a candidate's build; a
candidate's tag file names them all. Every stack driver (this one, the soak, the
robustness and the PERF stacks) pins the gateway's built-in environments to the images under test with
`[runtime.builtin_images]`: Minimal to the runtime, Workstation to `TQA_WORKSTATION_IMAGE`, which is required, because
the engine is shared and its bare `tqa-runtime:workstation` tag may be another build's (a candidate's). Before the
stack is removed, every sandbox it created must have run one of those images (or one the suite built itself, which it
declares in `TQA_BUILT_IMAGES`); a sandbox on any other build fails the run, naming it. A gateway image from before
`[runtime.builtin_images]` (without the label `org.tensorquay.gateway.builtin-images`) would refuse the key, so its
stack is refused, unless the run sets `TQA_UNPINNED_BUILTINS=1` (the Gate 9 run's A/B baseline does): it then says its
built-ins come from the engine's tags, and the sandbox image guard still applies.
`TQA_DEMO_PROTOCOL` selects the wire protocol of the fake model's route: `openai_chat` (the default),
`openai_responses` or `anthropic_messages`, which also gets the output limit that protocol requires. Any other value
fails before a file is written. `TQA_FAKE_MODEL_IMAGE` names the fake model's image, required like the other
`TQA_*_IMAGE` values.
It prints its gateway URL, runs WEB-E2E-004
against that URL, verifies the host workspace, and removes
the temporary installation. Before it stops the stack it reads the task's usage rows and secret-read rows (E2E-AUDIT-001,
`deploy/tests/demo_run_ids.py`) and prints them: every usage row and the route key's read must name the task's run,
which the runtime sends as `X-TQA-Run-ID`. A row without a run is found by its task, since the relay records the task
from the runtime token. `TQA_WEB_EVIDENCE_DIR` optionally selects a directory for light and dark screenshots.
On any failure, before it removes the sandboxes, the driver keeps the stack's logs (every Compose service's and each
of the installation's sandbox containers', the last 5000 lines of each, redacted) in `TQA_WEB_EVIDENCE_DIR/stack-logs`,
or else in a new `tqa-demo-logs-*` folder under the system's temporary directory, and prints where. The real-stack
robustness contracts (`deploy/tests/robustness.py`, behind GW-I-018, GW-E-020, GW-I-066 and E2E-IDLE-019) do the same
on a failure, in `TQA_ROBUSTNESS_EVIDENCE_DIR/stack-logs` or a new `tqa-robustness-logs-*` folder.
The existing browser suite uses its fake front end; this separate contract requires `TQA_STACK_URL` and the
synthetic credentials supplied by the driver.
`TQA_STACK_BROWSER` selects the browser for every suite: `chromium` (the default) or `webkit`, which stands in
for Safari and needs `playwright install webkit` and its host libraries; any other value fails before a file is
written. The log names the browser.
`TQA_STACK_GREP` runs only the suite's browser tests whose titles match it (Playwright's `--grep`); the suite's own
check of what a whole run leaves behind is then skipped, and the log says so. A failure the driver finds after the
browser's output is named in the log with its type and redacted message.

Run `TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite ux` for WEB-E2E-018. It selects `demo-long.json`,
discovers a non-loopback IPv4 interface and binds only that address. `TQA_UX_HOST` can select another local IPv4
interface. This test-only LAN binding exercises the browser's plain-HTTP behavior using synthetic credentials.
The driver allows twelve owned runtime instances for the six width/theme cases, gives the browser a ten-minute
deadline, checks each conversation's corrected code and README on the host, and removes its installation on failure
as well as success. No production limits or bindings change. The suite compares reviewed screenshots and writes
bounded JSON observations, including failures, when `TQA_WEB_EVIDENCE_DIR` is set. See `web/README.md` for candidate
capture and visual-review instructions.

Run `TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite environment` for E2E-ENV-010. It adds the
`environment.yml` overlay with a local scripted scenario: create a test file in Minimal, switch to Workstation,
run pytest on the retained file, and use the installed headless browser to screenshot a local page. The browser
checks the recorded switch and successful tool output; the driver verifies the unchanged file and PNG in the same
host workspace before cleanup. No packages or browser binaries are downloaded by the scenario.

Run `TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite queue` for the queued WEB-E2E-018 path.
Use a gateway with admission support. The owned configuration sets `[admission] slots=1, per_user=1`. The scripted
model uses prompt selection (TK-U-036): a task whose first message says "Hold the slot" gets a held reply (`wait_ms`,
TK-U-035) that keeps its run active and the slot taken until the holder presses Stop; a task that says "Wait for a free
slot" answers at once. The browser checks the queued response, disabled controls, reload, waking, completion and a
second queued turn over earlier idle history at both desktop widths and themes. No idle deadline is shortened; nothing
is checked on disk, since no tool runs.

Run `TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite egress` for the web side of SEC-001. The owned configuration
enables the policy proxy with one unrelated allowed host; the scripted model fetches a reserved `.invalid` name, which the proxy
refuses without any outside network. The browser checks the live refusal frame, the single quiet line, the denied fetch line and
replay, and records the observed destination for the driver.

Run `TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite files` for WEB-E2E-021 (task 068c). The browser uploads a
small CSV and attaches it to a message; the scripted model reads it with a shell command and writes `report.md` and
`rows.txt`. The files panel lists and previews them, the Changes tab shows both as added with a diff, and a second message
revises the report, shown as modified with its removed and added lines. An upload over the 25 MiB limit is refused with
`upload_too_large`. The driver then checks the disk: the stored upload, the revised report, and one snapshot per message
under the gateway's storage, outside the workspace and without `uploads/` or `.tqa/`.

Run `TQA_DOCKER_TESTS=1 python3 deploy/tests/demo.py --suite asleep --backend firecracker` for WEB-E2E-286 and 287: a page
left open over a microVM whose idle time is 20 s, in eight situations of 65 s each. It needs a KVM host, takes about
fifteen minutes, and is refused on Docker, where a workspace is read without its sandbox and there is nothing to watch.

Use `--keep` to explore the stack manually instead. The driver prints the private file containing its bootstrap
token and keeps the stack running until Ctrl-C. That shutdown removes the demo's containers, volumes and files.

The soak uses `TQA_DOCKER_TESTS=1 python3 -B deploy/tests/soak.py --hours 2 --seed 731 --output <new-evidence-directory>`
(SOAK-002's short run) or `--hours 24` (SOAK-001…003, PRD M5), with `TQA_GATEWAY_IMAGE` and `TQA_RUNTIME_IMAGE` set to the
accepted builds. The driver resolves immutable image IDs, creates its own installation, runs eight conversations
(`--conversations 4` for the earlier short shape) with two independent SSE clients each, then compares every client's
ordered full receipts with paginated storage. Over a long run each conversation slot starts a new conversation (a
generation) two cycles before its script or message cap runs out, never while a fault in that slot or a stack-wide
fault (an engine stall, a database outage, a full disk) awaits its witness;
the retiring conversation gets the same receipt and run checks as the end of the run. Seeded stream/link cuts occur every 30–120 seconds. The owned gateway restarts every 30 minutes in the 2 h run, and
every 2 hours through hour 12 of the 24 h run (SOAK-003); the final drain has a separate ten-minute bound. Link faults pause an owned runtime for a seeded
121–150 seconds, then unpause it, requiring gateway link closure, runtime re-registration and unchanged container, address
and credential binding. This needs no extra runtime capability and works without Linux SOCK_DESTROY support. An
unprivileged PID-namespace observer samples the gateway's RSS and open descriptors every 30 seconds, next to the database's
size and connection count; it has no host namespace, mounts, daemon socket or network. Growth is judged per gateway
lifetime of at least 4 hours: after a 1-hour warm-up, the median of the next hour against the last hour, and a
least-squares slope projected to 24 hours, both under 5 % for RSS, descriptors and connections. The 24 h run's last
12 hours are free of restarts, so PRD M5 is judged on that one 12-hour lifetime; the 2 h run reports growth as not judged.
Evidence includes every client's receipt file per generation, fault witnesses, restart retry attempts, RSS/DB
high-water marks, and the gateway's and model's logs hour by hour (each hour cut at 8 MiB with a marker). Any link-cut run failure fails the soak; only exhausted provider retries within an announced gateway
restart window are allowed. A model attempt the runtime gave back because its own link to the gateway was down (a `gateway_link` retry, CORE-U-062) is not counted among the spent attempts, and the result lists those waits as `gateway_link_retries`. A `store_unavailable` notice outside every database fault (the gateway's store timed out on a busy host) is accepted as load only if that conversation completes a run within 180 seconds of it; notices within 10 seconds of each other are one stall, more than 5 stalls in any hour fail, and the result counts them as `store_unavailable_under_load`. Tool timeouts are recorded only for tools already running when their runtime was paused, through
ten seconds after unpause; other tool errors fail, and each conversation must still perform successful shell and file-read work.
Besides the reconnect plan, a seeded disruption plan (`deploy/tests/soak_disruptions.py`) kills the gateway (every 2 hours, only in hours 12–24 of the 24 h run), restarts, stops (60–180 s) and crashes the database (every 3, 6 and 12 hours), kills a random sandbox every 15 minutes (SOAK-004) and cuts a runtime's network for 5–60 seconds every 20–40 minutes, and stalls the engine every 45–90 minutes: for 60–120 seconds, the calls that change containers (create, start, stop, kill, wait, delete) are held for 20–90 seconds, answered with a 500, or dropped. Each stall retires one idle conversation's sandbox as it starts, so its replacement goes through the stalled engine; the stall counts as witnessed only when at least one call met it and that replacement runs. The gateway reaches the engine through a small proxy (`deploy/tests/engine_proxy.py`) for this; its socket sits in a directory only the running user can enter, since it reaches that user's whole engine, and nothing on the host is loaded. Each engine connection's proxy threads end with it. The harness's own engine commands (kill, stop, start, pause, inspect, network) wait up to 180 seconds and are tried once more after a timeout; each one slower than 15 seconds is recorded as a measurement (`engine_slow` in the journal and `slow_engine_commands` in the result: the command, its seconds, the host's I/O pressure then), never as the soak's failure, and a retry that finds the first try took effect counts as done. Only both tries timing out fails the run. The driver also checks its own thread count on every pass and stops with a plain error past 1000, since threads count against the user's process limit that the user's other work shares; each resource sample records the count (`driver_threads`). The storage root sits on a bounded tmpfs (`--storage-mib`, 64 MiB by default) mounted at its path inside the rootless engine's own mount namespace, where the gateway's and the sandboxes' bind mounts resolve; every 4 hours a throwaway, unprivileged helper container fills it for 60–120 seconds and then frees it (`deploy/tests/soak_disk.py`). Inside that window plus a 180-second margin, a tool may fail with `No space left on device`, and a conversation may meet the full disk as the `io` notice (its runtime's storage failed), the `sandbox_failed` notice (a replacement could not be created), or a `run.resumed` in a replaced sandbox, whose tool in flight when the disk filled then comes back `interrupted`, as after a kill. The gateway's own bound applies: it replaces a sandbox that keeps stopping at most 4 times in 10 minutes, waiting 0, 5, 15 and 45 seconds, and a 5th loss is a retryable `sandbox_failed` followed by the `failed` state. So up to 4 resumes per conversation per window pass, each at least its delay after the one before. Every client checks the notices: each loss is announced as `destroyed` with its delay, its replacement comes as `creating` no sooner than that, there are at most 4 in 10 minutes, and `failed` comes only after `sandbox_failed`. A 5th resume, or one sooner than its delay, fails (the loop guard). What decides is recovery: every such conversation must complete a run within 180 seconds of the free. While the disk is full the other conversations send nothing, and one idle conversation sends a message on purpose: it passes on a clean typed refusal (an HTTP error naming a code) or on acceptance followed by the same recovery. The probe waits at most half the fill for a conversation with no run in flight; if none is idle by then it is skipped and recorded, never sent into a busy run (which is answered `busy`). Each replacement's destroy, create and resume times are recorded. Nothing else is excused. The tmpfs is unmounted before the installation is removed. This needs rootless Docker; `--reconnect-only` uses neither the proxy nor the tmpfs. `--exclude KIND` (repeatable) leaves one disruption kind out on purpose, for example `disk_full` while a product fix for it is pending; the result records `excluded_kinds`, and without `disk_full` the storage root stays on the host disk. Each kind happens at least once in the 2 h run. `--backend firecracker --hours 8` is the microVM run (R3, on a KVM host with `TQA_VMM_IMAGE` and `TQA_FC_KERNEL_DIR` as for `deploy/firecracker`). It installs through the microVM stack's own steps. It restarts the gateway every 2 hours through hour 4, so hours 4–8 are one gateway lifetime judged for growth. It plans every kind except the link cut (the guest's network runs through a tap inside the VM host) and the full disk (each workspace is its own block image; SBX-C-015 covers that path). A paused VM's link counts as back once the gateway closed it and a client received a new snapshot. A cut runtime network (Docker) counts as back once the runtime logs its link's replay, a client receives a new snapshot, or new events made after the restore reach the conversation's clients: a cut shorter than the gateway's 90-second link liveness bound leaves the link up, so a run in flight streaming on is the witness. `--model real --hours 4 --conversations 4` is the real-model run (R4, SOAK-001's run with a real local model). The operator starts an OpenAI-compatible model server on a GPU reserved for the run, and names it with `TQA_SOAK_MODEL_URL` (reachable from the gateway container) and `TQA_SOAK_MODEL_NAME` (`TQA_SOAK_MODEL_CONTEXT`, default 32768). A server on its own Docker network is reached by naming that network in `TQA_SOAK_MODEL_NETWORK`: the gateway joins it beside its own three. A server that needs a key gets it from the file named in `TQA_SOAK_MODEL_KEY_FILE` (one token), which becomes the route's secret in the installation's `secrets.toml` and nowhere else. The `local` route then points there. Each message is a small shell and `read_file` task. The run keeps to reconnect faults and a gateway restart every hour. Progress counts completed model responses, and the tool-name check allows any registered tool. After the drain, the orphan audit (`deploy/tests/soak_orphans.py`, PRD M5) requires, within two minutes, that every sandbox container of the installation is running and belongs to one of the soak's conversations (one each), that containers and `sandbox_instances` rows match one to one and every row is live, that every per-sandbox network has a container, and that no labelled volume is unused. Each fault has a recovery window that no other fault enters; while the database is down the driver sends nothing and skips its database sample. A client dropped while the database is down is witnessed once it is back, since its replay needs the database: its 60-second witness time starts when the database's window ends. Until then its reconnects get typed errors, accepted only inside the database window: 502 or 503, or 504 `timeout` when a database call hangs to its bound. The client waits the answer's `Retry-After` (1 to 5 seconds) before trying again. A stream already open must stay open through it. An unsequenced control frame the client doesn't know (such as `message.queue`, a message held while a run finishes) is counted per conversation as `control_frames` and never fails the run; an unknown sequenced frame still does. After a sandbox kill, the in-flight tool may return `interrupted` and the run may resume once, within 180 seconds; nothing else is excused. A gate run's plan must cover every client and runtime, checked before the stack starts, and every planned fault must run. `--reconnect-only` keeps the Gate 2 shape without disruptions. `--rehearsal` runs a five-minute plumbing check and never counts as gate evidence. The hidden `--rotate-after N` is test-only and needs `--rehearsal`: each conversation is replaced after N responses, so a rehearsal proves the generation path. `--teams-every MIN` and `--desktops-every MIN` (each off unless given, whole minutes from 2 to 60, Docker and the fake model only; `deploy/tests/soak_mix.py`) add agent teams and Desktop tasks to the mix: agent teams are turned on, the lanes run on a second scripted model of their own (`fake-model-mix`, route `mix`; a helper takes its lead's route) so the slots' model and script stay as they are, and the Desktop image `TQA_DESKTOP_TEST_IMAGE` names is pinned by ID (the journal and the result record its ID and digests). Beside the slots and outside their fault plan, one team at a time (a lead and two helpers on their own copies, each reporting, then `done`) and one Desktop task at a time (keys, typing, a wait and `observe`) run, each started every MIN minutes; each must end as scripted within 15 minutes, is then deleted (the lead with its helpers) and must give back what it held within 5 minutes. The mix's audit (`soak_mix_audit.py`) counts, every 5 minutes and at the end, helpers' sandboxes and workspace copies, the team log, teams, queued team turns, sandbox token reservations, desktops in use against `desktop.max_sessions`, their processes, browser profile folders and screenshot files; each is 0 before the first lane conversation and must be back at 0 at the end. The result's `mix` section holds each lane's conversations and every count at the start, its high water and the end. The driver removes
its containers and temporary installation on exit; keep its bounded evidence directory outside the repository.

