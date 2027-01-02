import { ApiError } from "../api/error";
import type { MessageKey, Translate } from "../i18n/translate";
import { requestFailureMessage } from "../transcript/action-failure";
import "./catalogue";

/** The gateway's refusals of a change, each with what the person can do. */
const REFUSED: Readonly<Record<string, MessageKey>> = {
  history_changed: "leftOut.newHere",
  run_active: "leftOut.errWorking",
  message_waiting: "leftOut.errWaiting",
  message_unanswered: "leftOut.errUnanswered",
  helpers_started: "leftOut.errHelpers",
  team_helper: "leftOut.errHelper",
  too_many_left_out: "leftOut.errTooMany",
  not_found: "leftOut.errGone",
};

/** The page shows something else than the gateway has: it reads the task again. */
export const isStale = (error: Error) =>
  error instanceof ApiError && error.code === "history_changed";

/** The gateway refused, so nothing was changed. Any other error doesn't say whether the change was made. */
export const isRefusal = (error: Error) =>
  error instanceof ApiError && error.status >= 400 && error.status < 500;

/** Why nothing was changed, in the reader's language. */
export function refusal(error: Error, t: Translate): string {
  const key = error instanceof ApiError ? REFUSED[error.code] : undefined;
  return key ? t(key) : requestFailureMessage(error, t);
}
