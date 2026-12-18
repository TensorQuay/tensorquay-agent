import type { QueuedMessage } from "../protocol/generated/api";

import type { Transcript } from "./types";

/**
 * Whether a message wasn't sent because its task's environment never started for it (GW-I-322). The gateway keeps such
 * a message, with its files, and lists it as dropped.
 */
export const notStarted = (reason: string | undefined) =>
  reason === "sandbox_failed" ||
  reason === "runtime_start_failed" ||
  reason === "decision_engine_unavailable";

/**
 * The listed messages that stand on their own cards in the conversation, and nowhere else (WEB-U-637): a person's,
 * whose environment didn't start, until a later run has started. From then on they are in the bar over the box, as
 * every other message that wasn't sent.
 */
export function onCards(
  dropped: readonly QueuedMessage[],
  { run, runs }: Transcript,
): QueuedMessage[] {
  const started = Date.parse((run.id && runs[run.id]?.startedAt) || "");
  return dropped.filter(
    (message) =>
      !message.origin &&
      notStarted(message.reason) &&
      !(started > Date.parse(message.created_at)),
  );
}
