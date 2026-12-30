import type { MessageValues } from "../i18n/message";
import { english, type MessageKey, type Translate } from "../i18n/translate";

import { actionFailure, failureSentence } from "./action-failure";
import { type Failure, knownFailure } from "./failure-keys";

/** What a transcript notice says: a catalogue message, or text the runtime supplied (never translated). */
export type Copy =
  | { key: MessageKey; values?: MessageValues }
  | { raw: string }
  | { failure: Failure }
  // A refusal's code, worded when shown: the failures' table may arrive after the notice is made (WEB-U-706).
  | { failureOf: string }
  // A failed run, worded when shown for the same reason: what was here at its arrival stayed on the page beside the
  // right words (WEB-U-723).
  | { run: { code: string; reason: string; provider: string | null } }
  // A connector the agent can't use, by its code: its words load with the turns that show it (WEB-U-721).
  | { connector: string; code: string };

/** A catalogue message for a notice. */
export function message(key: MessageKey, values?: MessageValues): Copy {
  return values ? { key, values } : { key };
}

/** A failed run's reason, as its catalogue key: its plain words, never the recorded diagnostic. */
export const runReason = (run: {
  code: string;
  reason: string;
  provider?: string | null;
}): MessageKey =>
  knownFailure(run.code, run.reason, run.provider)?.reason ??
  "run.stoppedUnknown";

/** The notice's words in the reader's language. */
export function noticeText(
  copy: Copy,
  t: Translate = english,
  admin = false,
): string {
  if ("raw" in copy) return copy.raw;
  if ("failure" in copy) return failureSentence(copy.failure, t, admin);
  if ("failureOf" in copy)
    return failureSentence(actionFailure(copy.failureOf), t, admin);
  if ("run" in copy) return t(runReason(copy.run));
  if ("connector" in copy) return copy.connector;
  return t(copy.key, copy.values);
}
