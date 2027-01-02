import type { Action, MessageResult } from "../api/action";
import { ApiError } from "../api/error";

/** A message without a clear answer yet, and how many times it is on its way or waits to be asked for again. */
export type Unanswered = { action?: Action<MessageResult>; going: number };

/**
 * By task, text and files, the last one sent standing last: the same text and files again are that message, also after
 * its person left the page and came back (WEB-U-625). It holds the text, so it is emptied when a session ends or
 * another begins.
 */
export const unanswered = new Map<string, Unanswered>();

/** A task's message by its words and files. */
export const messageKey = (
  task: string,
  text: string,
  files: readonly string[],
) => JSON.stringify([task, text, files]);

/** It may have arrived all the same: no answer, or a server's error, which may come after the message was stored. */
export const unclear = (error: unknown) =>
  error instanceof ApiError &&
  error.code !== "sandbox_failed" &&
  (error.status < 400 || error.status >= 500);

/**
 * Sends it with its key. An `earlier` press's message may have arrived without a clear answer and been cancelled since:
 * that key is used up, and only gets the cancelled one's answer. Pressed again, its person wants it sent, so it goes out
 * once more as a message of its own (WEB-U-873). Once they `left` the page nothing new is sent: the words go back.
 */
export async function deliver(
  one: Unanswered,
  earlier: Unanswered["action"],
  make: () => Action<MessageResult>,
  left: () => boolean,
): Promise<MessageResult> {
  const action = (one.action ??= make());
  const response = await action.execute();
  if (response.executionStatus !== "cancelled" || action !== earlier)
    return response;
  if (left()) throw new ApiError(409, "cancelled", "It was cancelled."); // copy-lint: not user copy
  one.action = make();
  return one.action.execute();
}

/**
 * The task took it. With it go the task's older ones that nobody asks for any more: the same words sent later answer
 * something else, and with the old key the gateway would take them for the old message (WEB-U-626).
 */
export function answered(key: string, one: Unanswered): void {
  one.going--;
  if (unanswered.get(key) !== one) return;
  const task = key.slice(0, key.indexOf(",") + 1);
  for (const [other, { going }] of unanswered) {
    if (other === key) break;
    if (!going && other.startsWith(task)) unanswered.delete(other);
  }
  unanswered.delete(key);
}

/**
 * Its turn stands in the task, so it arrived, whatever came of its answer: the same words sent from now on are another
 * message (WEB-U-914). A press that still waits for that answer goes on with its own.
 */
export function arrived(key: string, one: Unanswered): void {
  if (unanswered.get(key) === one) unanswered.delete(key);
}

/**
 * It isn't asked for any more. Without an error this press never went out, as another message was on its way
 * (use-request.ts): what that one asked for stays. Refused, the same words again are another message; without
 * a clear answer, this one.
 */
export function givenUp(key: string, one: Unanswered, error: unknown): void {
  one.going--;
  const ended = error ? !unclear(error) : !one.going && !one.action;
  if (ended && unanswered.get(key) === one) unanswered.delete(key);
}
