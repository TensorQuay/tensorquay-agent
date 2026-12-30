import { ApiError } from "../api/error";
import type { QueuedMessage } from "../protocol/generated/api";

import type { Transcript } from "./types";

/**
 * Whether a message wasn't sent because its task's environment never started for it (GW-I-322). The gateway keeps such
 * a message, with its files, and lists it as dropped.
 */
export const notStarted = (reason: string | undefined) =>
  reason === "sandbox_failed" ||
  reason === "runtime_start_failed" ||
  reason === "decision_engine_unavailable" ||
  Boolean(reason?.startsWith("start_"));

/**
 * The key of a failed start's words: its cause, where the gateway names one (WEB-U-817, WEB-U-822), else its code. The list
 * may name a cause newer than this page; its words are then the code's (`actionFailure`, WEB-U-887). "Too old" is said for
 * what the person left out only where something is left out: any other old environment is one to be updated.
 */
export const startFailure = (
  code: string,
  cause?: string | null,
  leftOut = false,
): string => {
  if (!cause || code === "runtime_too_old") return code;
  return cause === "too_old" && leftOut ? "runtime_too_old" : `start_${cause}`;
};

/**
 * Whether the answer to a message says so. A 4xx refused it before anything was stored, as for a decision engine that is
 * switched off: the message is nowhere but here.
 */
export const keptUnstarted = (error: unknown) =>
  error instanceof ApiError && error.status >= 500 && notStarted(error.code);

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

/**
 * Whether one of the messages that wait keeps the person from going back to an earlier point: one that a run will take. A
 * report that waits for room in its workspace starts nothing, and the gateway allows it then, too (WEB-U-888).
 */
export const holdsBack = (held: readonly QueuedMessage[]) =>
  held.some(({ cause }) => cause !== "workspace_quota");
