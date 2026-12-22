import type { MessageValues } from "../i18n/message";
import { english, type MessageKey, type Translate } from "../i18n/translate";

import { actionFailure, failureSentence } from "./action-failure";
import type { Failure } from "./failure-keys";

/** What a transcript notice says: a catalogue message, or text the runtime supplied (never translated). */
export type Copy =
  | { key: MessageKey; values?: MessageValues }
  | { raw: string }
  | { failure: Failure }
  // A refusal's code, worded when shown: the failures' table may arrive after the notice is made (WEB-U-706).
  | { failureOf: string }
  // A connector the agent can't use, by its code: its words load with the turns that show it (WEB-U-721).
  | { connector: string; code: string };

/** A catalogue message for a notice. */
export function message(key: MessageKey, values?: MessageValues): Copy {
  return values ? { key, values } : { key };
}

/** The notice's words in the reader's language. */
export function noticeText(copy: Copy, t: Translate = english): string {
  if ("raw" in copy) return copy.raw;
  if ("failure" in copy) return failureSentence(copy.failure, t);
  if ("failureOf" in copy)
    return failureSentence(actionFailure(copy.failureOf), t);
  if ("connector" in copy) return copy.connector;
  return t(copy.key, copy.values);
}
