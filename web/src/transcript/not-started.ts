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
  reason === "decision_engine_unavailable";

/**
 * The key of a failed start's words: its cause where this page knows it, else its code. The gateway keeps the
 * code one that every page knows and names the cause beside it (WEB-U-817); a cause newer than this page says no more than
 * the code (WEB-U-819).
 */
export const startFailure = (code: string, cause?: string | null): string =>
  cause === "memory"
    ? "start_memory"
    : cause === "killed"
      ? "start_killed"
      : cause === "history"
        ? "start_history"
        : code;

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
