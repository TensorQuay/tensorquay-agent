import type { QueuedMessage, QueuedMessages } from "../protocol/generated/api";

import type { Item, Transcript } from "./types";

type Seen = Pick<Transcript, "items" | "sandbox" | "run" | "recovery">;

/** Whether an item is a person's turn from past `seq`: its id has its event's sequence. */
export const turnPast = (item: Item, seq: number) =>
  item.kind === "user" &&
  !item.wake &&
  !item.channelWake &&
  !item.brief &&
  !item.origin &&
  Number(item.id.slice("user-".length)) > seq;

/**
 * The person's messages that no run has taken yet, for their place at the transcript's end (WEB-U-820): waiting for a
 * place or an environment, or handed to one that hasn't taken them, may have been lost, and is started again. By the
 * journal's own order, never by their text: the list says how far the journal went when it was read, and a person's turn
 * past that is the one that took them. An older gateway says neither that nor `taken`: its waiting messages show while
 * the task waits, as they did.
 */
export function untaken(
  list: QueuedMessages | null,
  { items, sandbox, run, recovery }: Seen,
  /** Those that stand there already: one put back keeps its place until a run takes it. */
  standing: readonly QueuedMessage[] = [],
): QueuedMessage[] {
  if (!list) return [];
  const { seq } = list;
  const waits = sandbox === "queued" || sandbox === "creating";
  if (seq === undefined ? !waits : items.some((item) => turnPast(item, seq)))
    return [];
  // Put back by the gateway between two environments: held behind no run, so its place is still here. A page whose
  // history still loads has no environment yet either: only the gateway's word that one was lost says so.
  const between = seq !== undefined && (waits || recovery !== null);
  return list.items.filter(
    (message) =>
      !message.team_wake &&
      !message.channel_wake &&
      !message.lead_brief &&
      !message.origin &&
      (message.state === "waiting_for_slot" ||
        (message.state === "sent" && message.taken === false) ||
        (message.state === "held" &&
          run.status !== "running" &&
          (between || standing.some(({ id }) => id === message.id)))),
  );
}

/** The messages that stand at the transcript's end, and how far the journal was known to go with none of them taken. */
export type Standing = { seq: number | undefined; messages: QueuedMessage[] };

/**
 * What stands there by the list just read. One that left the list was taken, by an event the list already counts (`seq`)
 * and that may still be on its way to the page: it keeps its place until the transcript has come that far, or it would
 * stand nowhere meanwhile. But one put back is listed when it goes out too: out of the list, it was cancelled. Everything else in the list holds at once, also on a page whose history still loads.
 */
export function standing(
  list: QueuedMessages | null,
  transcript: Seen & Pick<Transcript, "lastSeq">,
  before: Standing | null,
): Standing {
  const messages = untaken(list, transcript, before?.messages);
  const ahead = list?.seq !== undefined && list.seq > transcript.lastSeq;
  if (!list || !before || !ahead) return { seq: list?.seq, messages };
  const left = before.messages.filter(({ id, state }) => {
    const listed = list.items.find((item) => item.id === id);
    if (!listed) return state !== "held";
    return listed.state === "sent" && listed.taken !== false;
  });
  const still = untaken(
    { items: left, ...(before.seq === undefined ? {} : { seq: before.seq }) },
    transcript,
    left,
  );
  return { seq: before.seq, messages: [...still, ...messages] };
}
