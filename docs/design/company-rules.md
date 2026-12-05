# Company-wide rules for small companies: company instructions and role packs

**Status:** the direction decided by the product owner on 1 Dec 2026 ("the small version": instructions every agent of
the company gets, and ready-made role packs; no approvals, no workflow engine). This note proposes how; the choices
marked *recommended* stand unless the product owner or the technical lead says otherwise before the build.
**Asked for:** the product owner, 22 Nov 2026 ("if we target enterprise customers, we have to have something"), then
"ours target sme": a small company wants every employee's agent to behave the same way without each person setting it
up, and wants a good start for common jobs.

## 1. What exists today

- **Agent profiles** (ADR-0012): a named agent with instructions (up to 16 KiB), a model route, an environment, a
  built-in tool list, skills, connectors and MCP servers, policy rules (ask or deny only) and run limits. Personal
  ones, and shared ones an administrator makes for everyone. A profile only narrows what the installation allows.
- **The installation's policy and rules,** and the **network rules** (Settings › Internet access): the one hard
  guardrail. A model can ignore an instruction; it can't reach a host the network refuses.
- **The catalogue** (`docs/catalog`): tested MCP servers and templates an administrator copies into an installation.

What's missing: text that every task's agent reads, whatever profile (or none) the person picked; and a quick way to
get a good shared profile for a common job.

## 2. What people see

- **Settings › Company** (administrators): one text box, "Instructions for every agent", up to 8 KiB, with an example
  (language and tone, what never to do with customer data, who to ask). Saved after a confirm, versioned and audited
  like other settings. Every member can read it (Settings › Company shows it read-only to them): rules people can't
  see are rules they can't follow or question.
- **The task:** the agent gets the company's instructions first, then its profile's, then the workspace's own
  instruction files. A change reaches a task at its next run.
- **Settings › Agent profiles › Add from a role pack** (administrators): a short list of ready-made packs, each a
  shared profile with its instructions, a suggested environment, and the skills and connectors it uses when the
  installation has them (Finance: invoices and a monthly close checklist; Sales: follow-ups and a customer summary;
  HR: leave and onboarding; Office: letters, minutes and translation). Adding one makes an ordinary shared profile the
  administrator can then change; a pack never updates a profile behind their back.

## 3. How it works

1. **Storage:** company instructions are one settings field (versioned with the settings, audited without the text in
   the log). Role packs are files in the repository (`docs/catalog/roles/<name>.md` with the profile as TOML, as the
   catalogue's other entries), bundled into the gateway image at build time and listed by a read-only route.
2. **Delivery to the agent** (*recommended*: a session field). The runtime gets the company text in its session, as a
   new optional field (one protocol revision), and its prompt places it before the profile's instructions, labelled
   as the company's. A runtime older than the revision gets nothing and the page says the installation's runtime
   images are older than the gateway (as for any revision). *Alternative, rejected:* fold the text into the profile
   the session already carries; a task with no profile would then need a made-up one, and a 16 KiB profile would
   leave no room.
3. **Bounds:** 8 KiB of UTF-8 without NUL; the same key-shape guard as other free text (a value that looks like a key
   is refused with the field named, never echoed).
4. **No enforcement beyond the network:** the instructions are guidance the model follows, as a profile's are. Hard
   limits stay where they are: the network rules, the policy and profile rules, the run limits. The page says so in
   one line, so no one mistakes the text for a guarantee.

## 4. Tests (rows to add before the code)

- Settings: administrators only; versioned save with a key; the 8 KiB bound and the key-shape refusal; members read
  it; the audit row without the text.
- The prompt: company text first, labelled, then the profile's, then workspace files; absent when empty; a change seen
  at the next run, never mid-run.
- Role packs: the list; adding one makes a shared profile equal to the pack; a second add of the same pack asks for a
  new name; a pack naming a connector the installation lacks is added without it and says so.
- The real stack: a company rule ("always answer in Malay") followed by a task with no profile, with a shared profile
  and with a personal one; the page at phone width in dark mode.

## 5. Size

About 3 to 5 days: the settings field and page, the session field and the prompt (with its protocol revision), four
role packs written and tried on the local model, and the tests above.
