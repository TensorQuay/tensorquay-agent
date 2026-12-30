"use client";

import { useCallback, useLayoutEffect, useRef, useState } from "react";

import { useT } from "../i18n/I18nProvider";
import type { QueuedMessages } from "../protocol/generated/api";

import {
  actionFailure,
  failureSentence,
  requestFailureMessage,
} from "./action-failure";
import { keptUnstarted, notStarted } from "./not-started";
import type { Transcript } from "./types";
import { turnPast } from "./untaken";

/** A new task's first message, sent before its page opened: the gateway's number for it, and its words. */
export type FirstMessage = { id: string; text: string };

type Prompt = {
  id: number;
  text: string;
  /** How far the task's journal was known to go as it was sent; null: nothing was known yet. */
  after: number | null;
  /** The gateway's number for it, once accepted. */
  message: string | null;
  /** The gateway's list was asked for again since it was accepted. */
  asked: boolean;
  failure: number;
  accepted: boolean;
  /** Sent again from its card, which stays its place: never put back in the box (WEB-U-637). */
  again: boolean;
};

/** What the page knows of the task besides its transcript, whose history may still load. */
export type Known = {
  opening?: Transcript | undefined;
  /** The gateway's list of its messages; null: not read yet. */
  list?: QueuedMessages | null;
  /** An administrator may have a step of their own after a failure. */
  admin?: boolean;
};

/**
 * Whether a run took the message: by the journal's own order, never by a count of turns, which an old task's history
 * raises while it loads (WEB-U-830), nor by its words. A person's turn past the point the journal had come to took it; the
 * gateway's list, which knows it by its number, says how far that is while nothing has taken it.
 */
function taken(
  { after, message, asked }: Prompt,
  { items, lastSeq }: Transcript,
  list: QueuedMessages | null,
  /** The list can't be read now. */
  unlisted: boolean,
): boolean {
  const mine =
    message === null ? undefined : list?.items.find(({ id }) => id === message);
  const waits = mine && (mine.state !== "sent" || mine.taken === false);
  if (waits && list?.seq !== undefined) after = Math.max(after ?? 0, list.seq);
  // Sent before the page knew anything of the task. A list asked for since, without it, counts the turn that took it; one
  // that can't be read, or an older gateway's, doesn't say how far the journal goes, and any turn has to do.
  if (after === null && list?.seq !== undefined)
    return asked && lastSeq >= list.seq;
  if (after === null && !list && !unlisted) return false;
  const past = after ?? 0;
  return items.some((item) => turnPast(item, past));
}

/** Tracks an unconfirmed prompt through HTTP acceptance, stream acknowledgement and definitive failure. */
export function usePrompt(
  transcript: Transcript,
  request: { pending: boolean; error: Error | null },
  initial: FirstMessage | null,
  /** The gateway's list of messages can't be read, so it can't show one whose environment didn't start. */
  unlisted = false,
  { opening, list, admin = false }: Known = {},
) {
  const [draft, setDraft] = useState("");
  const [prompt, setPrompt] = useState<Prompt | null>(() =>
    initial
      ? {
          id: 1,
          text: initial.text,
          // The task began with it.
          after: 0,
          message: initial.id,
          asked: false,
          failure: 0,
          accepted: true,
          again: false,
        }
      : null,
  );
  const [restored, setRestored] = useState<number | null>(null);
  const t = useT();
  const latest = useRef(transcript);
  // The furthest the journal was ever said to go: the opening's word is replaced by the task's record, which has none.
  const known = useRef<number | null>(null);
  useLayoutEffect(() => {
    latest.current = transcript;
    const said = [opening?.lastSeq, transcript.lastSeq || undefined, list?.seq];
    for (const seq of said)
      if (seq !== undefined) known.current = Math.max(known.current ?? 0, seq);
  }, [transcript, opening, list]);
  const unconfirmed =
    prompt && !taken(prompt, transcript, list ?? null, unlisted);
  const frameFailure =
    unconfirmed && (transcript.actionFailure?.generation ?? 0) > prompt.failure
      ? transcript.actionFailure
      : null;
  const failure = !request.pending
    ? frameFailure
      ? failureSentence(actionFailure(frameFailure.code), t, admin)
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
      // Without a list to ask, the transcript is all there is to go by.
      after: known.current ?? (list === undefined ? 0 : null),
      message: null,
      asked: false,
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
  /** The gateway's list was asked for again, after this message was accepted. */
  function asked(next: Prompt) {
    setPrompt((now) => (now?.id === next.id ? { ...now, asked: true } : now));
  }
  return {
    draft,
    setDraft,
    begin,
    accepted,
    asked,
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
          /** It didn't come from the box: sent once more, it leaves the box alone, too. */
          again: prompt.again,
        }
      : null,
  };
}
