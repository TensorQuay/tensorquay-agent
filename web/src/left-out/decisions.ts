import type { TurnView } from "../transcript/present";

/*
 * The three questions of ADR-0048 that are the Product Owner's to answer, each in one place. As proposed:
 *  1. The text of the person's own message goes back into the box, before what is there, and its files beside it.
 *  2. A part that is brought back stands in its old place, and what was sent since stays.
 *  3. No point before a lead's helpers were started while their team is open, and none on a helper's own task.
 */

/** What a person wrote in the message they go back before. */
export type Own = { text: string; files: readonly string[] };

/** 1. The box after going back before a message: `null` leaves it as it is. */
export function boxAfter(own: Own | null, draft: string): Own | null {
  if (!own) return null;
  return {
    text: draft.trim() ? `${own.text}\n\n${draft}` : own.text,
    files: own.files,
  };
}

/** 2. What the page asks for: the part itself, by where it begins; everything without one. Never what was sent since. */
export const backFrom = (from: number | null) =>
  from === null ? {} : { from };

/** The agent's call that starts a helper. */
export const HELPER_STARTED = "start_member";

/** 3. Whether the task led a helper that was started in these turns or after them, left out or not: the agent would forget it. */
export const helpersSince = (turns: readonly TurnView[], first: number) =>
  turns
    .slice(first)
    .some(({ activities }) =>
      activities.some(
        ({ tool }) => tool.name === HELPER_STARTED && tool.status === "ok",
      ),
    );
