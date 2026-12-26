"use client";

import { MAX_ATTACHMENTS } from "../files/use-attachments";
import type { QueuedMessage } from "../protocol/generated/api";

// What the composer needs of the waiting messages on every task page (WEB-U-014): how many turns they go as, and one
// message in its sentence. The block itself loads only when something can wait (waiting-loader.ts, WEB-U-681).

/** One turn's bounds at the gateway (`MAX_USER_MESSAGE_BYTES`, `MAX_ATTACHMENTS`), and the blank line it joins with. */
export const MAX_TURN_BYTES = 64 * 1024;
export const SEPARATOR_BYTES = 2;
export const bytes = (text: string) => new TextEncoder().encode(text).length;

/** Whether the gateway would refuse the text for its size; one that can't be is never counted (a key press each). */
export const tooLong = (text: string): boolean =>
  text.length * 3 > MAX_TURN_BYTES && bytes(text) > MAX_TURN_BYTES;

/**
 * How many turns the person's waiting messages go as, by the gateway's join (`actions/held.rs` `join`): in order, texts
 * joined with a blank line up to 64 KiB and files counted once up to 32; one that doesn't fit starts the next turn, and a
 * turn no person typed goes alone, so the messages after it start another.
 */
export function turnsOf(held: readonly QueuedMessage[]): number {
  let turns = 0;
  let open = false;
  let size = 0;
  let files = new Set<string>();
  for (const message of held) {
    if (message.origin) {
      open = false;
      continue;
    }
    const length = bytes(message.text);
    const added = new Set(
      message.attachments.filter((path) => !files.has(path)),
    );
    if (
      open &&
      (size + SEPARATOR_BYTES + length > MAX_TURN_BYTES ||
        files.size + added.size > MAX_ATTACHMENTS)
    )
      open = false;
    if (!open) {
      turns += 1;
      open = true;
      size = length;
      files = new Set(message.attachments);
      continue;
    }
    size += SEPARATOR_BYTES + length;
    for (const path of added) files.add(path);
  }
  return turns;
}

/** Where the message goes in its sentence; no message holds it. */
const PLACE = "\u0000";

/**
 * A waiting message in its sentence, its own words apart: they keep room beside a long lead-in, or get lines of their
 * own below it (WEB-E2E-177).
 */
export function WaitingText({
  text,
  say,
}: {
  text: string;
  say: (text: string) => string;
}) {
  const [before, after] = say(PLACE).split(PLACE);
  return (
    <span className="composer-queued-line">
      {before}
      <span className="composer-queued-text">{text}</span>
      {after}
    </span>
  );
}
