import type { LeftOutPart } from "../protocol/generated/protocol";

import { boxAfter, type Own } from "./decisions";
import type { Box } from "./go-back";
import { isPart } from "./parts";

type Put = { from: number; put: string; was: string; files: string[] };
/** What going back put into each task's box, the newest last: a person can go back further, and further again. */
const kept = new Map<string, Put[]>();

const holds = ({ from, through }: LeftOutPart, seq: number) =>
  from <= seq && seq <= through;

/** A change that was asked for and whose answer was lost: what still has to follow, should it have been made. */
type Asked = {
  from: number;
  /** The part it makes. */
  part: LeftOutPart;
  own: Own | null;
  count: number;
};
const asked = new Map<string, Asked>();

export const unheard = (id: string, change: Asked) => asked.set(id, change);
/** Whether the change that makes this part is still to be heard of: once it was, everything that follows it is done. */
export const waits = (id: string, part: LeftOutPart) =>
  isPart(asked.get(id)?.part ?? null, part);

/** Bringing back that was asked for and whose answer was lost: its part, or everything (null). */
const askedBack = new Map<string, LeftOutPart | null>();
export const unheardBack = (id: string, part: LeftOutPart | null) =>
  askedBack.set(id, part);

/**
 * The change this page had asked for without hearing the answer, if this part is the very one it makes. A wider one, of
 * this page or of another tab, is none (WEB-U-916), and the point is out with it: there is nothing more to hear of.
 */
export function heard(id: string, part: LeftOutPart): Asked | null {
  const change = asked.get(id);
  if (!change || !holds(part, change.from)) return null;
  asked.delete(id);
  return isPart(part, change.part) ? change : null;
}

/** Puts the person's own message back into the box (WEB-U-738). */
export function putBack(id: string, from: number, own: Own | null, box: Box) {
  asked.delete(id);
  // Without words of its own the box stays, and so does what is known of it: that part may have gone into this one.
  const next = boxAfter(own, box.draft);
  if (!next) return;
  const there = new Set(box.files.items.map(({ path }) => path));
  const files = next.files.filter((path) => !there.has(path));
  box.setDraft(next.text);
  box.files.adopt(files);
  kept.set(id, [
    ...(kept.get(id) ?? []),
    { from, put: next.text, was: box.draft, files },
  ]);
}

/**
 * The part is back, or everything (null): what going back had put into the box for it goes out again, unless the person has
 * changed it. The words of a part that stays out stay.
 */
export function takeOut(id: string, part: LeftOutPart | null, box: Box) {
  askedBack.delete(id);
  const all = kept.get(id) ?? [];
  let { draft } = box;
  // The newest first, each only as it was put there: the part may hold several points that were gone back to in a row.
  for (let last = all.at(-1); last; last = all.at(-1)) {
    if (part && !holds(part, last.from)) break;
    all.pop();
    if (draft !== last.put) {
      all.length = 0;
      break;
    }
    draft = last.was;
    for (const { key, path } of box.files.items)
      if (path !== null && last.files.includes(path)) box.files.remove(key);
  }
  if (all.length === 0) kept.delete(id);
  if (draft !== box.draft) box.setDraft(draft);
}

/** The task's list has come anew: a part whose bringing back was never answered is in again, so the rest follows now. */
export function heardBack(id: string, parts: readonly LeftOutPart[], box: Box) {
  const part = askedBack.get(id);
  if (part === undefined) return;
  if (parts.some((one) => !part || holds(one, part.from))) return;
  takeOut(id, part, box);
}
