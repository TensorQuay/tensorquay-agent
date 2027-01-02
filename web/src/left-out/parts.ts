import type { LeftOutPart } from "../protocol/generated/protocol";
import type { Transcript } from "../transcript/types";

/** What the person left out of the task (ADR-0048), in the history's order, as the gateway keeps it. */
export type Parts = readonly LeftOutPart[];
/** One empty list for every task without any, so a memo holds. */
export const NO_PARTS: Parts = [];

/** The sequence of the event an item of the transcript stands for; 0 for one that has none. */
export const seqOf = (id: string) =>
  Number(/^(?:user|notice)-(\d+)$/.exec(id)?.[1] ?? 0);

/** The part an event lies in. */
export const partAt = (parts: Parts, seq: number): LeftOutPart | null =>
  parts.find(({ from, through }) => from <= seq && seq <= through) ?? null;

/** Whether two parts are the same one. */
export const isPart = (one: LeftOutPart | null, other: LeftOutPart) =>
  one?.from === other.from && one.through === other.through;

/**
 * The part that going back to before the message at `from` makes, as the gateway does (`with_point`): up to the last event,
 * and one with the part before it, unless a message lies between them.
 */
export function partMade(
  { items }: Pick<Transcript, "items">,
  parts: Parts,
  from: number,
  through: number,
): LeftOutPart {
  const last = parts.findLast((part) => part.through < from);
  const between = items.some(
    ({ kind, id }) =>
      kind === "user" && last && seqOf(id) > last.through && seqOf(id) < from,
  );
  return { from: last && !between ? last.from : from, through };
}

/**
 * The transcript with the run that counts for its header and its box: the newest one, unless its message is left out;
 * then the last one that is in, or none.
 */
export function counted(transcript: Transcript, parts: Parts): Transcript {
  if (parts.length === 0) return transcript;
  const out = (id: string) => partAt(parts, seqOf(id)) !== null;
  const newest = transcript.items.findLast(({ kind }) => kind === "user");
  if (!newest || !out(newest.id)) return transcript;
  const kept = transcript.items.findLast(
    (item) => item.kind === "user" && !out(item.id),
  );
  const id = (kept?.kind === "user" && kept.runId) || null;
  const status = (id && transcript.runs[id]?.status) || "idle";
  return { ...transcript, run: { id, status } };
}
