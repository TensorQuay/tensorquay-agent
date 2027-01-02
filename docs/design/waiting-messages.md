# Messages waiting for the agent

Status: approved by the Product Owner on 18 Dec 2026 (the mock-up "Waiting messages: now and proposed"), for 18.6.0.
This note says how it is built and which tests prove it, before any code.

## The question

While a run goes on, each message a person sends waits behind it (GW-I-129) and shows over the message box as its own
line: "Sends when the agent finishes: …", with Send now and Cancel. With two or more waiting:

- the same label repeats on every line;
- every line has its own Send now, though all waiting messages go out together as one turn, and any Send now sends
  them all;
- Send now stops the agent's run, and nothing says so;
- the person's words and the buttons look alike;
- a typo means Cancel and typing it all again.

## Decided

One **Waiting to send** block over the message box, said once: "Waiting to send · goes to the agent as one message
when it finishes". Under it, the waiting messages in the order they will go, shown as the one message the agent gets:
the person's words in the message style, one after another, with a blank line's space between them (the gateway joins
them with a blank line, `actions/held.rs` `join`). Then:

- **Stop and send now**, one button for the block. It says what it does: the run stops, and the waiting messages go
  at once as one message. After it worked, one quiet line says so: "Stopped the agent and sent your waiting messages
  as one. What it had done is kept."
- **✕ on each message** removes that one (today's Cancel).
- **A click on a message puts it in the box to edit.** The message keeps waiting, marked as being edited, until the
  edit is sent; then the edit replaces it at the end of the waiting list (see "An edit that is left", below).
- **On a phone** the button goes under the messages, full width, and each message and each ✕ keeps a touch target of
  at least 44 px.

A watcher's lines that wait after a failed run are not part of this block: they have a state of their own (`waiting`) and
one row under it (ADR-0048, section 14; WEB-U-808).

## What the gateway already gives (no new route)

- `GET /api/v1/conversations/{id}/messages/queued` (`listQueuedMessages`): each message's `id`, `text`,
  `attachments`, `author`, `created_at` and `state` (`held`, `waiting_for_slot`, `dropped`, `sent`), with `origin`,
  `team_wake`, `channel_wake` and `lead_brief` for turns no person typed. The page reads it again on every
  `message.queue` frame (`use-held.ts`).
  Since 18.7.0 a message handed to an environment whose run hasn't begun is in the list too (GW-I-652), as `sent` with
  `taken: false`: that environment may still end, and the message then goes to the next one. The answer's `seq` is the
  task's newest event when the list was read. A journaled message carries no key, so the page tells by the order: a
  person's turn after `seq` is the message, taken since. Both fields are absent from an older gateway.
- `DELETE …/messages/queued/{message_id}` (`cancelQueuedMessage`): removes a message that waits, held behind a run or
  for its sandbox; `409 message_sent` once it was handed to the agent (GW-I-595). Only the message's state changes; its
  files stay in the workspace's uploads.
- Send now (`api.sendNow`, the `send_now` action, GW-I-406): stops the run; every waiting message goes out as the next
  turn.

**Edit needs no route.** The click copies the text (and its files) into the box and asks nothing of the gateway. Sending
the edit is the cancel of the waiting message, then the send of the edit, one after the other. A cancel that answers
`409 message_sent` means the agent already got the first version: the edit is then not sent by itself. The edit, once
sent, is a new message at the end of the line, which is what a person who edits expects.

## Components (web)

- `transcript/Composer.tsx`: the held list (`composer-held`, today one `<li>` per message with `SendNow` and Cancel)
  becomes a `WaitingBlock` of its own (`transcript/WaitingBlock.tsx`), so the Composer only places it. `SendNow` stays
  the button's behaviour (keeps the focus while the stop is on its way, WEB-U-273) with the new label.
- `transcript/use-held.ts`: unchanged in what it reads. `remove(id)` serves ✕. The message being edited is the page's
  own state (its id), never the gateway's: other tabs and people see it waiting as usual. Sending the edit is
  `remove(id)`, then the ordinary send; a `409` from the remove keeps the edit in the box with the line that says why.
- `transcript/use-prompt.ts` (`setDraft`): an empty box gets the text; a box with a draft gets it after a blank line.
  The box takes the focus with the caret at the end.
- `files/use-attachments.ts`: a new `adopt(paths)` puts already uploaded files back as the box's chips (status done),
  as a draft restored after a failed send does with text. Today the box can't take back files it didn't upload.
- `i18n/locales/*.json`: the new strings in all ten languages (`composer.waitingTitle`, `composer.waitingGoes`,
  `composer.stopAndSendNow`, `composer.stoppedAndSent`, `composer.removeWaiting`, `composer.editWaiting`); French
  no-break spaces and the Chinese checks as for every string.

What stays as it is:

- **Someone else's waiting message** (a shared task) is in the same block, marked "From <email>". The task's owner can
  remove it (✕) as today, but never edit it: their edit would send another person's words as their own.
- **A turn no person typed** (a watcher's, another task's: ADR-0042; a team's or a channel's wake) goes alone, never
  joined (`held::join` `alone`), so it keeps its own line under the block ("Goes to the agent when it finishes: …"),
  with its first words as plain text on one line; a watcher's wakes that go as one turn (GW-U-250) are one line, with how
  many reports it holds and one button for all (decided on 25 Dec 2026, WEB-U-805, WEB-U-806).
- **While the desktop is taken over** the block says "goes as one message when you hand back the desktop", and has no
  Stop and send now (as today, no Send now). The lines of turns no person typed say "Goes to the agent when you hand
  back the desktop: …" (WEB-U-807).
- **A team lead's page** keeps its own wording for a held message (WEB-U-402) inside the block.
- **Dropped messages** (the run failed or was stopped) keep today's lines with Send again and Dismiss.
- **A message waiting for a place** (`waiting_for_slot`) stays the person's waiting bubble in the transcript.
- **A message no run has taken yet** (`taken: false`, WEB-U-820) stands there the same way, under "Starting…", through
  every start that fails, until its turn is in the transcript; it can't be cancelled any more. `transcript/untaken.ts`
  has the rule.
- **Past one turn's limits** (64 KiB of text or 32 files, `MAX_USER_MESSAGE_BYTES`, `MAX_ATTACHMENTS`) the gateway
  sends the rest as a further turn. The block then says "goes as N messages", from the same rule.

## An edit that is left

An edit can be left: the person reloads, closes the tab, or the agent finishes before the edit is sent. Three ways:

- **(a) Cancel at once, the text kept in the unsent store** (`unsent/store.ts`). That store is sessionStorage, for
  12 hours: the text survives a reload in the same tab, but not a closed tab, another tab or another device, and files
  are not kept (only that there were some). A person who clicks and then closes the tab loses the message: the agent
  never gets it, and nothing says so. If the agent finishes meanwhile, the message was already taken out, so the next
  turn goes without it.
- **(b) The message keeps waiting while it is edited** (chosen). Nothing is asked of the gateway until the edit is
  sent; then the waiting message is cancelled and the edit sent. Left by a reload, a closed tab or another device, the
  message still waits and goes as written: nothing is lost, only the edit's text (the box doesn't keep it, as no draft
  is kept today). Overtaken by the agent (the run ends first), the message goes as written; sending the edit then gets
  `409 message_sent` from the cancel, so the edit isn't sent by itself: the page says the agent already got the first
  version, and the person sends the edit as a new message or leaves it. The agent never gets both versions unasked,
  and never neither.
  If the cancel works but the send of the edit then fails, the waiting message is gone and the edit stays in the
  box as any failed send's text does today (WEB-U-001: `Composer.test.tsx`, "clears immediately during delivery,
  restores on failure" and "keeps the draft after a rejected action"), with the send's own failure line; sending it
  again is the person's.
- **(c) A replace route** (`PUT …/messages/queued/{message_id}` with the new text, in one transaction). It would also
  keep the message's place in the line. It needs a new route, its OpenAPI entry and the web's fake front, for one
  benefit (the place) that the approved design doesn't ask for; (b) gets the same safety from the two existing calls.

Recommended: **(b)**. Its one gap is the edit's own text on a reload; keeping it (as the unsent store does after a
lapsed sign-in) can come later without changing the rule.

## Tests

New rows: WEB-U-645 to WEB-U-650, WEB-E2E-196 to WEB-E2E-199 (WEB-U-650 and WEB-E2E-199: an edit left by a reload, and
one overtaken by the agent). Rewritten for the block, each still proving what it proved: WEB-U-079, WEB-U-563,
WEB-E2E-155, WEB-E2E-177.
