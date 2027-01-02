# ADR-0030: A workspace service over the runtime link for microVM workspaces

## Status

Proposed

## Date

2026-09-26

## Context

On the Firecracker backend a workspace is an ext4 block image that the gateway must never mount or read while a VM
holds it (ARCHITECTURE §4.5): "the gateway reads workspace files only through the runtime inside the sandbox". Today
the files API, uploads, message attachments and run changes answer `409 files_unavailable` there (GW-I-057). Fork
needs no runtime: it copies the image as an opaque file (§4.6, GW-I-064).

The runtime link carries typed JSON frames with a size cap (§9), and until now only one-way ones: the gateway delivers
actions and configuration, the runtime sends events. A files request needs an answer, so the link needs its first
request/reply exchange. The runtime also needs the same manifest walker the gateway uses for run changes on Docker,
so that both backends produce identical snapshots.

## Decision

1. **A workspace service in the runtime** answers gateway requests about the workspace its own sandbox mounts:
   `list`, `read`, `stat`, `upload`, `manifest` and `blobs`. Paths are confined with the tools crate's workspace path
   policy (symlinks resolved against `/workspace`, `..` refused, `.tqa/` hidden at the root). The HTTP endpoints,
   their authorisation, limits and response shapes do not change; on Docker the gateway keeps reading the directory.
2. **Request/reply on the link** (protocol revision 7, ADR-0026):
   - the gateway sends `workspace.request { request_id, op }` and `workspace.cancel { request_id }`;
   - the runtime answers with `workspace.reply { request_id, part, last, result }`, where `result` is a payload or
     `error { code, message, retryable }`;
   - `request_id` is gateway-assigned per link and never reused on it;
   - the gateway bounds pending requests per link, applies its I/O timeout and the HTTP request's cancellation to
     each, sends `workspace.cancel` on either, and fails every pending request when the link drops;
   - a reply for an unknown or finished id is dropped and counted;
   - replies are unsequenced and never stored, forwarded to clients or put in events;
   - a `blobs` reply is one `blob_part` per chunk, each blob's chunks contiguous and in the requested order. A runtime
     that can produce none of the requested blobs (their files changed, or it never listed them) answers a single
     `error` part with `not_found`, which the gateway reads as "no copies". Any other error fails the snapshot, which
     is logged and never holds a message back.
3. **Bounds** are named constants in `tqa-types` (`WORKSPACE_CHUNK_BYTES` 128 KiB of data per part, which fits under
   `MAX_FRAME_BYTES` once encoded; `MAX_WORKSPACE_STAT_PATHS` 64; `MAX_WORKSPACE_BLOB_HASHES` 256). Every size and
   count the HTTP layer enforces today comes from `[files]` configuration and is carried in the request, so the runtime
   has no second configuration. The per-link pending bound is gateway configuration.
4. **Trust rule.** The runtime is inside the sandbox and may be controlled by the model. It can only misreport the
   workspace its own sandbox already mounts, which the model can already change. The gateway still validates every
   reply as untrusted input: sizes, counts, UTF-8 names and paths without traversal, and the SHA-256 of every blob it
   stores. A reply can never answer another request or reach another workspace. No secret, mount or egress is added.
5. **Which runtime answers.** The runtime of the workspace's live sandbox. With none, the gateway starts the
   conversation's sandbox through the normal path (admission, fair queue, quota); it idles out as usual. It never
   starts a sandbox for a conversation the caller may not run: a read-only sharee is served by an existing sandbox or
   refused.
6. **Dependency.** The pure manifest walker (skip rules, records, hashing) moves from `tqa-gateway` into `tqa-tools`
   unchanged, and `tqa-gateway` gains the edge `tqa-gateway → tqa-tools` (ARCHITECTURE §3, gate G-07). Both sides then
   build snapshots with one implementation.

## Consequences

- Files, uploads, attachments and run changes work on the microVM backend with the same API and limits as on Docker.
- A files request can cost a VM start (about 140 ms p50, PERF-011) when no sandbox is live. That start counts against
  admission like any other.
- Runtimes below revision 7 are refused with `426 runtime_too_old` until rebuilt, as for every revision.
- The gateway links `tqa-tools`. That crate stays pure (ARCHITECTURE §3), so the gateway gains no host API through it.
- Snapshot sizes and contents for run changes cross the link. They are bounded by `[files]` snapshot limits, and blobs
  the gateway already stores are not sent again.
- The codecs, the gateway's reply validation and the service's path confinement are parsers and validators: 100 % lines and regions
  plus mutation testing (ENGINEERING-GUARDRAILS §2.2).

## Amendment 2026-12-06: a person's files never wait for a sandbox place (18.4.0)

**Context.** The 18.4.0 real-use run (5 and 6 Dec 2026, the local 27B model, the default four places) found that a
person's upload to a microVM task was refused `429 busy` whenever every place was held. Decision 5 starts the task's
sandbox for any files request, and the code refused the request instead of queueing it. Queued work retires the least
recently active idle sandbox to make room (GW-I-158); a files request did not, so it waited until someone else's work
made room or an idle sandbox timed out (`idle_seconds`, 600). Most places were held by idle sandboxes of finished tasks.
14 of 20 microVM tasks waited 20 s to 10½ min to attach their files, and one was refused for 15 min and never started.
The web said "Upload failed" and held Send. Docker workspaces never wait: an upload is written to the host folder. On 6
Dec 2026 the Product Owner chose that an upload must never need a place, as on Docker.

**Decision.**

1. **An upload needs no sandbox.** With a live sandbox on the workspace (the task's own or the lease holder's), the
   upload goes through it as before. With none, the gateway keeps it under its storage root, in `staged/<workspace>/`,
   with Docker's rules: the name sanitised; never overwriting, so a name the workspace is known to hold, or another
   kept upload's, gets the next free one; the per-file limit; and the upload space counted as the kept bytes plus what
   the workspace's `uploads/` held when the gateway last counted it. The answer is the same `201` with the same
   `uploads/<name>` path. The names the workspace is known to hold are those of its latest run-changes snapshot and
   every upload the gateway stored in it since.
2. **Kept uploads go in first.** Before the gateway uses a live sandbox on that workspace, it copies every kept upload
   into `uploads/` through the workspace service (the same `upload` operation), oldest first, and removes each kept
   copy once the runtime has stored it: before a user message is delivered (and before that message's run-changes
   snapshot), and before a files request is answered. Each copy is recorded and its kept file removed in one step,
   so a request that goes away never leaves an upload to be copied twice. A copy the workspace refuses for good (its
   upload space taken meanwhile by files made inside it, or a lower per-file limit) keeps that upload until there is
   room and goes on with the next; any other failed copy keeps it and the later ones for the next time. Failures are
   logged; they never hold a message back.
3. **A name taken inside is followed.** The runtime names a copied upload as Docker would. If it stores it under
   another name (a file the gateway did not know of, such as one the agent made, took the name), the next message
   delivered that names the kept name, within 7 days, names the stored file: it carries the person's upload. A later
   message naming that name means the file under it then, as one picked from the files does.
4. **Attachments are checked without a sandbox** when each names a kept upload. A message naming a file that only the
   sandbox holds still needs it, as before.
5. **A read makes room.** A files request that must start the task's sandbox while every place is held asks for the
   least recently active idle sandbox to retire, as queued work does: a lease holder that may hand over goes first; for
   an owner at its cap, only an idle sandbox of its own; on a full host, the owner's, else anyone's; a busy or pinned
   sandbox never goes, and nobody else's goes when that frees no place for this one. It waits for a place for up to half the gateway's I/O bound (`io_timeout`,
   which bounds every request; 5 s by default), leaving the rest for the start. Only then is it refused, `429 busy`
   with `Retry-After`. The web says it is waiting for a free place and asks again by itself.
6. Kept uploads are removed with their workspace, and copied with a fork before its image.

**Consequences.**

- On a microVM install, a person's upload, and a message that attaches it, never wait for a place.
- The next run starts after its kept uploads are copied in, at the link's speed.
- Kept uploads use the gateway's storage, at most the upload space per workspace.
- Opening the files of a stopped task can still wait while every place runs a task, and the page says so.
- The transcript shows what the agent was given: the stored name, where the runtime stored an upload under another
  name than the one the person was given.
- A kept upload the workspace refuses for good stays kept until there is room; a message that attached it reaches the
  agent without it, as on Docker when a file goes between the check and the delivery.
- A fork taken while kept uploads go into its source may hold one of them twice, the second under the next free name.

## Amendment, 24 Dec 2026: a page that shows a file by itself starts no sandbox

Point 5 of the amendment above was written for a person who opens the files of a task. A page also reads files that
nobody asked for: the pictures in a task's messages, as they come into view. On a microVM installation each such read
started the task's sandbox, took a place, and could ask an idle sandbox to retire (found in reading on 24 Dec 2026).

**Decision.** `GET …/files/content` and `GET …/files/download` take `if_awake=true`. With no live sandbox on the
workspace the answer is then `409 sandbox_not_ready` at once: nothing is started, no place is waited for, nobody is asked
to retire. With one, and on Docker, the answer is the same as without it. Who may read is asked first, as before. Without
the parameter nothing changes, so a click still wakes the sandbox, and programs see no difference.

**Consequence.** The page shows such a file as a card that says it can be opened, and only the person's press starts a
sandbox. A kept upload isn't read from the gateway's own storage either: it answers as the rest of the workspace does.

## Amendment, 27 Dec 2026: every question a page asks by itself starts no sandbox

The amendment above was about pictures. A task's page asks for more by itself: what its last run changed, the open file
list, an open preview or diff, a new pass for a page's preview. It asks as it loads, each time somebody comes back to its
tab, and again after a failure. On a microVM installation each of these started the task's sandbox. Measured on 18.6.4 with
an idle time of 20 s: a page nobody touched let the sandbox go; one whose tab was looked at every 10 s started it twice in
65 s, with no run in between.

**Decision.** `if_awake` is also taken by `GET …/runs/{run_id}/changes`, `GET …/runs/{run_id}/changes/diff` and
`GET …/files`, and as a field by `POST …/site`, with the same answer. The page sends it with everything it asks by itself.
It leaves it out for the one read that a person's press asks for: a view opened, a tab chosen, Refresh, Try again. A panel
that is open because it was left open on an earlier visit is nobody's press. `GET …/files/view` and `GET …/files/sheet` take
it too: the page reads an open file again by itself once a run changed it.

A file of a page's preview (`GET …/site/{pass}/…`) never starts a sandbox, without any parameter: the previewed page's own
script may ask for its data every few seconds, for as long as the tab is open. The person's act was the pass. So Reload,
Stop scripts and Run scripts take a new pass, as a person's press, when the sandbox is at rest or the old pass is over.

**Consequences.**

- An old task's last turn says "Press to see which files changed" where the page doesn't know. A panel that came with the
  page says that the task sleeps, and offers its files.
- What the page has read stays on it when the sandbox goes to rest.
- A read on a live sandbox doesn't count as use, as before: only a start and the task's own events move its idle time.
- A page from before keeps asking without the word and is answered as before. A gateway from before refuses the word on the
  file list, a file's preview, its bytes, the diff, a table and the pass, and the page asks again without it; on the
  changes it ignores it.
- A link followed inside a preview while the sandbox is at rest shows the gateway's answer in the frame: the page can't tell
  a person's click there from a script's. Reload brings the page back.

## Links

- ARCHITECTURE §3, §4.5, §4.6, §9, §12, §15; ENGINEERING-GUARDRAILS §1.4, §1.11, §8; DEV-GUIDELINES rules 7-10, 14, 22
- ADR-0006 (Firecracker), ADR-0011 (revision 7 is shared), ADR-0026 (protocol revision)
- TEST-PLAN GW-I-057, GW-I-064, WEB-E2E-021; the amendment of 6 Dec 2026: GW-I-409, GW-I-410, GW-I-411, WEB-U-564,
  E2E-VM-013; the amendment of 24 Dec 2026: GW-I-598; the amendment of 27 Dec 2026: GW-I-660, GW-I-675,
  WEB-U-826, WEB-U-827, WEB-U-836, WEB-U-837, WEB-E2E-286, WEB-E2E-287
