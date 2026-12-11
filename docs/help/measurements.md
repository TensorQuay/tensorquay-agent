# What we measured

The numbers behind the product's claims, each with the build it ran on, the date, how it was measured and the target
it is held to. They come from the [test plan](../TEST-PLAN.md)'s performance and soak suites, which run before every
release, and from the tests that run on every pull request. Where a number is missing or weak, the last section says
so.

Unless a section says otherwise, the measurements were taken on 1 December 2026 on release 18.3.1's code (commit
`26e4dc137`; 18.3.2 to 18.3.4 changed only the installer, some of the web app's messages and library versions), on one Linux host: an Intel Core Ultra 7 270K Plus, 62 GiB of memory,
an NVMe disk, Linux 7.0, rootless Docker, and KVM for the microVMs. Model time is never in them: the start, overhead and
load figures use a scripted test model that answers at once, so they measure the product, not a model. The release's
evidence is in its pull request ([#210](https://github.com/TensorQuay/tensorquay-agent/pull/210)). Release 18.4.0's own
runs are in the sections that name it: the disk inside a task, and the day-long run.

## Install

| What | Result | How |
|---|---|---|
| A fresh machine, from `git clone` to ready | 49 s, image downloads included | Ubuntu 24.04 with Docker Engine 29.10 from Docker's apt repository (a root daemon), 4 CPUs and 8 GB; the README's quick start on the v18.3.2 tag with the test model; then a first task, Done, opened from outside the machine. 2 December 2026, on a fast connection: the downloads are most of an install, so a slower one takes minutes. |
| The same, with the release's images already present | 13 s | The one-command installer from a fresh clone, 1 December 2026. |

## Starting a task

What a person waits for: from the moment the gateway accepts a message until the agent's run has started in its
sandbox, measured through the product's own API (PERF-010, PERF-011). The target is 3 s at the median.

| Sandbox | New task, p50 / p99 | Returning task, p50 / p99 |
|---|---|---|
| Docker container | 349 / 545 ms | 348 / 703 ms |
| Firecracker microVM | 498 / 578 ms | 372 / 396 ms |

A returning task is one that ran before and whose sandbox was removed after it sat idle, so its next message starts a
new one. A microVM's half second is about 150 ms to create its VM host, 250 ms for the guest to boot and the runtime
inside it to connect, and 80 ms to the run's start.

A **Desktop** task (a Docker container with a screen) started in 0.93, 0.72 and 1.11 s in three tries on the same
installation; on 18.3.0 it took 10.4 to 10.9 s, because the agent waited for the screen's warm-up, which now runs
beside it.

## Overhead and load

| What | Result | Target |
|---|---|---|
| The agent loop's own time per step, model time excluded: a 10-step run, release build, with its event journal (PERF-001) | p50 0.79 ms, p99 1.26 ms | p50 ≤ 50 ms, p99 ≤ 200 ms |
| Events from a run to the gateway and a watching client at 10,000 a second (PERF-002) | 550,000 sent, 550,000 stored; lag p50 1.6 ms, p99 8.6 ms | none lost; p99 ≤ 100 ms |
| What the gateway's relay adds to each model request (PERF-003) | p50 1.1 ms, p99 2.6 ms; the same to the first token | p50 ≤ 10 ms; first token p50 ≤ 20 ms |
| 16 live conversations on a gateway held to 2 vCPU and 4 GB (PERF-020) | no event dropped; CPU p95 23 %; memory 16 MB | none dropped; CPU < 70 %; memory < 1.5 GB |

## The disk inside a task

How fast a task's own disk is against the host disk it lives on, as a share of the host's speed: sequential and random
reads and writes, the same test inside the sandbox and on the host, one after the other (PERF-012). Targets: 80 % in a
Docker container, 70 % in a microVM. Measured on release 18.4.0's code (commit `89b773a18`) on 8 and 9 December 2026.

| Sandbox | Sequential write | Sequential read | Random write | Random read |
|---|---|---|---|---|
| Firecracker microVM | 121 % | 98 % | 92 % | 88 % |
| Docker container | 79 % | 100 % | 95 % | 96 % |

- **MicroVMs:** before 18.4.0 a microVM's disk ran at 36 to 86 % of the host's, under its target. 18.4.0's VM host
  image builds Firecracker from its source with worker threads that write straight to the disk; in 18 runs at one and
  two vCPUs every share was 73 % or more. Both sides' writes are timed until they are on the disk, the microVM's
  including the host's flush after them.
- **Docker containers:** over seven runs on this host, sequential writes varied from 69 to 90 % of the host's speed,
  four of them under the 80 % target, and random writes from 80 to 96 %; reads stayed at 96 % or more. The table shows
  the release check's own run. The container's disk path is the same as in 18.3, and the build before 18.4.0's final
  one varied the same way in runs taken in turn with it (sequential writes 75 to 90 %), so we read it as this host's
  spread, not a change in the product. We keep measuring it.

## Running for a day

The soak runs tasks around the clock with the test model and breaks things on purpose while they run: it kills and
restarts the gateway, kills sandboxes, drops connections and takes the database away. It passes when nothing crashes,
no event is lost or delivered twice, nothing is left behind, and the gateway's memory, open files and database
connections don't build up (SOAK-001 to SOAK-005).

- **22 to 23 November 2026, release 18.2.0: 24 hours, passed.** 239 Desktop tasks, each looking at the screen and
  acting on it, and 144 agent teams ran beside the usual load, through 1,318 injected faults of 11 kinds. Every
  measured resource stayed within its growth limit, and the end-of-run audit of sandboxes, networks and volumes found
  nothing left behind ([gate 10](../evals/gate-10.md), [gate 11](../evals/gate-11.md)).
- **30 November to 1 December 2026, release 18.3.0: Docker containers and microVMs side by side in one installation.**
  18.3.0 was released on the soak's first 12.5 hours; we stopped it at 15 h 36 min to free the host for 18.3.1's
  builds. 1,859 runs completed and 14 failed, every one of them inside the three planned database outages, where the
  gateway refuses work it can't record. The gateway's memory stayed between 39 and 47 MB, its average flat.
- **11 to 12 December 2026, release 18.4.0's final build: 24 hours, passed.** Docker containers and microVMs side by
  side, with 239 Desktop tasks and 144 agent teams beside the usual load, through 1,328 injected faults of 10 kinds.
  2,875 runs completed and 19 failed, every one of them inside the four planned database outages. Over the last 12
  hours, one gateway lifetime, its memory grew 1.1 % (at most 44 MB), its open files didn't grow and its database
  connections stayed within the pool's limits; every team and Desktop task left nothing behind once deleted.

## Local models without a GPU

A small model (qwen3:4b on Ollama) on a computer with no suitable GPU took 1½ to 5½ minutes for each step of a task, at
7 to 12 tokens a second; a short first task took about 7 minutes. Single, small tasks work; helpers and the desktop
need a GPU or a hosted model ([Running without a GPU](../user-guide/tasks.md#running-without-a-gpu)).

## Tests

| When | What | Count |
|---|---|---|
| On GitHub's runners: every pull request | Rust tests of every crate, those that need no Docker or KVM | 2,945 |
| Each pull request that changes the code a suite covers | The gateway's contract tests, against PostgreSQL | 1,639 |
| | Web app unit tests | 3,430 |
| | Browser tests of the web app, against a stand-in gateway | 901 |
| | The web app on a real gateway, database and sandboxes: a short set on each pull request, the full set nightly | 28 nightly |
| Before each release, on the Linux host with KVM | 53 integration steps for 18.3.1: among them the sandbox suite (227), the microVM gate (151), Firecracker (110), the Desktop's (7 and 13), root filesystems (12), the release checks (8), every real-stack browser suite, and the measurements above | 53 steps |

The [test plan](../TEST-PLAN.md) defines 1,925 test IDs, each saying what passes, and 1,732 of them are named in the
code of the tests that check them. 65 are security tests: a sandbox reaches only the gateway and the sites an
administrator allows, sandboxes can't reach each other, and keys never enter one.

## What isn't here yet

- **No agent benchmark score.** The figures above measure the product around the model. How well a task goes depends
  on the model you choose, and we will publish a comparison only with fixed tasks, a named model and repeated runs.
- **One kind of host.** The figures are from one Linux workstation. A Mac with Docker Desktop, and smaller machines,
  are not measured here.
- **Agent teams are experimental and off by default.** On the same tasks a team was as correct as one agent, at 7.5
  times the tokens ([gate 10](../evals/gate-10.md)).
