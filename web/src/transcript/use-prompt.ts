"use client";

import { useCallback, useLayoutEffect, useRef, useState } from "react";

import { useT } from "../i18n/I18nProvider";

import {
  actionFailure,
  failureSentence,
  requestFailureMessage,
} from "./action-failure";
import { keptUnstarted, notStarted } from "./not-started";
import type { Transcript } from "./types";

/** A new task's first message, sent before its page opened: the gateway's number for it, and its words. */
export type FirstMessage = { id: string; text: string };

type Prompt = {
  id: number;
  text: string;
  users: number;
  /** The gateway's number for it, once accepted. */
  message: string | null;
  failure: number;
  accepted: boolean;
  /** Sent again from its card, which stays its place: never put back in the box (WEB-U-637). */
  again: boolean;
};

/** Tracks an unconfirmed prompt through HTTP acceptance, stream acknowledgement and definitive failure. */
export function usePrompt(
  transcript: Transcript,
  request: { pending: boolean; error: Error | null },
  initial: FirstMessage | null,
  /** The gateway's list of messages can't be read, so it can't show one whose environment didn't start. */
  unlisted = false,
) {
  // The gateway's wake is a turn, but not the person's: it never confirms a message they sent (revision 13).
  const users = transcript.items.filter(
    (item) =>
      item.kind === "user" && !item.wake && !item.channelWake && !item.origin,
  ).length;
  const [draft, setDraft] = useState("");
  const [prompt, setPrompt] = useState<Prompt | null>(() =>
    initial
      ? {
          id: 1,
          text: initial.text,
          users: 0,
          message: initial.id,
          failure: 0,
          accepted: true,
          again: false,
        }
      : null,
  );
  const [restored, setRestored] = useState<number | null>(null);
  const t = useT();
  const latest = useRef(transcript);
  useLayoutEffect(() => {
    latest.current = transcript;
  }, [transcript]);
  const unconfirmed = prompt && users <= prompt.users;
  const frameFailure =
    unconfirmed && (transcript.actionFailure?.generation ?? 0) > prompt.failure
      ? transcript.actionFailure
      : null;
  const failure = !request.pending
    ? frameFailure
      ? failureSentence(actionFailure(frameFailure.code), t)
      : request.error
        ? requestFailureMessage(request.error, t)
        : null
    : null;
  const progress =
    unconfirmed && prompt.accepted && !failure
      ? transcript.sandbox === "queued"
        ? ("queued" as const)
        : transcript.sandbox === "creating"
          ? ("starting" as const)
          : null
      : null;
  // The gateway keeps a message whose environment didn't start, and lists it: its card is its place, not the box.
  const kept = frameFailure
    ? notStarted(frameFailure.code)
    : keptUnstarted(request.error);
  // A failed prompt restores once, so later typing is never replaced by the old text.
  if (
    unconfirmed &&
    failure &&
    !prompt.again &&
    (!kept || unlisted) &&
    restored !== prompt.id
  ) {
    setRestored(prompt.id);
    setDraft(prompt.text);
  }
  function begin(text: string, again = false): Prompt {
    const next = {
      id: (prompt?.id ?? 0) + 1,
      text,
      users,
      message: null,
      failure: transcript.actionFailure?.generation ?? 0,
      accepted: false,
      again,
    };
    if (!again) setDraft("");
    setPrompt(next);
    return next;
  }
  /**
   * A message the gateway holds for the running run: it isn't a pending turn, so nothing waits on screen. The box is
   * emptied only for a message that came from it, as `accepted` does: one sent again from the bar or a card leaves what
   * its person is writing, even the very same words (WEB-U-658). A message is known by its press, never by its words.
   */
  function held(next: Prompt) {
    setPrompt(null);
    if (!next.again) setDraft("");
  }
  /** A waiting message cancelled, here or in another tab (WEB-U-167): nothing waits on screen any more. */
  const withdraw = useCallback(() => setPrompt(null), []);
  function accepted(next: Prompt, message: string): boolean {
    setPrompt({ ...next, accepted: true, message });
    const failed = latest.current.actionFailure;
    const sent = (failed?.generation ?? 0) <= next.failure;
    if (sent && !next.again) setDraft("");
    return sent || notStarted(failed?.code);
  }
  return {
    draft,
    setDraft,
    begin,
    accepted,
    held,
    withdraw,
    failed: Boolean(frameFailure),
    waiting: Boolean(
      unconfirmed && prompt.accepted && !frameFailure && !progress,
    ),
    visible: unconfirmed
      ? {
          text: prompt.text,
          failure: failure ?? null,
          status: progress ?? ("sending" as const),
          message: prompt.message,
        }
      : null,
  };
}
