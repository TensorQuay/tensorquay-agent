import type { LeftOutPart } from "../protocol/generated/protocol";
import type { TurnView } from "../transcript/present";

import type { Point } from "./go-back";
import { justRead } from "./just-read";
import { seqOf } from "./parts";

/** How much of a message names it: on its turn's button, and among the answers that go. */
const NAMED = 60;
export const short = (text: string) =>
  text.length > NAMED ? `${text.slice(0, NAMED)}…` : text;

/** Whether the task's person typed this message: only then is there something to send again. */
export const typed = (prompt: NonNullable<TurnView["prompt"]>) =>
  !prompt.origin && !prompt.brief && !prompt.wake && !prompt.channelWake;

/**
 * Refused again right behind a left-out part that holds a refusal: the words it minds stand earlier. Then the turn that is
 * one answer further back; -1 when none is in.
 */
function furtherBack(
  turns: readonly TurnView[],
  first: number,
  out: readonly (LeftOutPart | null)[],
): number {
  const part = out[first - 1];
  if (
    !part ||
    !turns.some(
      ({ failure }, place) => out[place] === part && failure === "refused",
    )
  )
    return -1;
  for (let place = first - 1; place >= 0; place -= 1)
    if (!out[place] && turns[place]?.prompt) return place;
  return -1;
}

/** A turn's button before it is pressed: what every drawing needs, without a walk through the task (WEB-U-913). */
type Place = Omit<Point, "from" | "answers" | "read"> & { first: number };

/**
 * Where a turn's button goes back to (WEB-U-755), and the first turn that would be left out; null for a turn that has none:
 * one that goes on, one inside a left-out part, and the newest good answer, which nothing comes after. After refusals in a
 * row it is before the first of them, else a refused message would stay in; refused again behind a part that was left out
 * for it, one answer further back (WEB-U-739).
 */
export function placeOf(
  turns: readonly TurnView[],
  index: number,
  out: readonly (LeftOutPart | null)[],
): Place | null {
  const turn = turns[index];
  if (!turn || out[index]) return null;
  if (turn.status === "completed") {
    for (let next = index + 1; next < turns.length; next += 1)
      if (!out[next] && turns[next]?.prompt)
        return { first: next, before: false, further: false, own: null };
    return null;
  }
  const { prompt } = turn;
  if (!prompt || (turn.status !== "failed" && turn.status !== "cancelled"))
    return null;
  let first = index;
  let earlier = -1;
  if (turn.failure === "refused") {
    for (let place = index - 1; place >= 0; place -= 1) {
      const before = turns[place];
      if (!before || out[place]) continue;
      if (before.status !== "failed") break;
      if (before.failure === "refused" && before.prompt) first = place;
    }
    earlier = furtherBack(turns, first, out);
  }
  return {
    first: earlier < 0 ? first : earlier,
    before: true,
    further: earlier >= 0,
    own: typed(prompt)
      ? { text: prompt.text, files: prompt.attachments }
      : null,
  };
}

/** The same with all that its question says: made for a press, and for the one turn that names what was read. */
export function pointOf(
  turns: readonly TurnView[],
  index: number,
  out: readonly (LeftOutPart | null)[],
): Point | null {
  const found = placeOf(turns, index, out);
  if (!found) return null;
  const { first, ...place } = found;
  // A left-out part right before the point becomes one with what goes now, and the agent is told of both.
  let joined = first;
  while (joined > 0 && out[joined - 1]) joined -= 1;
  return {
    ...place,
    from: seqOf(turns[first]?.id ?? ""),
    answers: turns
      .slice(first)
      .flatMap(({ prompt, status }, place) =>
        !out[first + place] && prompt && status === "completed"
          ? [short(prompt.text)]
          : [],
      ),
    read: justRead(turns.slice(joined)),
  };
}
