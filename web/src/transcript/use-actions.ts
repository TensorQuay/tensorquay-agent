"use client";

import { useRef, useState } from "react";

import type { Action, MessageResult } from "../api/action";
import { api, ApiError } from "../api/client";
import { useRequest } from "../api/use-request";

import type { Transcript } from "./types";
import { usePrompt } from "./use-prompt";

/** Retains the idempotency key after uncertain delivery and observes accepted-message progress. */
export function useActions(
  id: string,
  transcript: Transcript,
  initialMessage: string | null = null,
  opening?: Transcript,
) {
  const message = useRequest();
  const cancel = useRequest();
  const now = useRequest();
  const messageAction = useRef<{
    intent: string;
    action: Action<MessageResult>;
  } | null>(null);
  const cancelAction = useRef<{ run: string; action: Action } | null>(null);
  const nowAction = useRef<{ run: string; action: Action } | null>(null);
  // The run that Stop went out for while the history still loads: its end comes behind that history, so the button says
  // so till then, or until another run goes.
  const [stopped, setStopped] = useState<string | null>(null);
  const prompt = usePrompt(transcript, message, initialMessage);
  /** A retry of the same text and files reuses the action's key; anything else is a new intent. */
  async function send(
    text: string,
    attachments: readonly string[] = [],
  ): Promise<boolean> {
    if (prompt.failed) messageAction.current = null;
    const next = prompt.begin(text);
    const intent = JSON.stringify([text, attachments]);
    const result = await message.run(async (signal) => {
      if (messageAction.current?.intent !== intent)
        messageAction.current = {
          intent,
          action: api.message(
            id,
            attachments.length
              ? { text, attachments: [...attachments] }
              : { text },
          ),
        };
      const response = await messageAction.current.action.execute(signal);
      if (response.executionStatus === "failed") {
        messageAction.current = null;
        throw new ApiError(
          503,
          "sandbox_failed",
          "The environment could not start. Retry your message.", // copy-lint: not user copy
        );
      }
      return response;
    });
    if (!result.ok) return false;
    messageAction.current = null;
    // Held for the running run (GW-I-129): the composer lists it until it goes out; no waiting bubble meanwhile.
    if (result.value.held) {
      prompt.held();
      return true;
    }
    return prompt.accepted(next);
  }
  /**
   * Stops the run that goes. While a task's history still loads, the transcript's run is an old one passing by, and a
   * cancel for that does nothing: the task's record names the one that goes (WEB-U-617).
   */
  async function end(
    request: typeof cancel,
    last: typeof cancelAction,
    action: (run: string) => Action,
  ): Promise<void> {
    const { run } = transcript;
    if (!opening && (!run.id || run.status !== "running")) return;
    await request.run(async (signal) => {
      const goes = opening
        ? (await api.conversation(id, signal)).run_id
        : run.id;
      if (!goes) return;
      if (last.current?.run !== goes)
        last.current = { run: goes, action: action(goes) };
      await last.current.action.execute(signal);
      // Send now starts the next run, which can be stopped at once.
      if (request === cancel) setStopped(goes);
    });
  }
  const stop = () => end(cancel, cancelAction, (run) => api.cancel(id, run));
  /** Send now: the run stops, and the messages waiting behind it go out as the next turn. */
  const sendNow = () => end(now, nowAction, (run) => api.sendNow(id, run));
  return {
    send,
    stop,
    sendNow,
    draft: prompt.draft,
    setDraft: prompt.setDraft,
    prompt: prompt.visible,
    withdraw: prompt.withdraw,
    sending: message.pending || prompt.waiting,
    cancelling:
      cancel.pending ||
      now.pending ||
      (opening !== undefined &&
        stopped !== null &&
        (opening.run.id ?? stopped) === stopped),
    error: message.error ?? cancel.error ?? now.error,
  };
}
