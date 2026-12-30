"use client";

import { useEffect, useRef, useState } from "react";

import type { Action } from "../api/action";
import { api, ApiError } from "../api/client";
import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";
import type { QueuedMessages } from "../protocol/generated/api";

import { keptUnstarted } from "./not-started";
import type { Transcript } from "./types";
import {
  answered,
  arrived,
  deliver,
  givenUp,
  messageKey,
  unanswered,
  type Unanswered,
} from "./unanswered";
import { turnPast } from "./untaken";
import { usePrompt, type FirstMessage } from "./use-prompt";

const late = () => import("./left-behind");

/** Retains the idempotency key after uncertain delivery and observes accepted-message progress. */
export function useActions(
  id: string,
  transcript: Transcript,
  initialMessage: FirstMessage | null = null,
  /** Told of a message the gateway holds, for the page to list it at once (WEB-U-610). */
  onHeld?: (message: {
    id: string;
    text: string;
    attachments: string[];
  }) => void,
  opening?: Transcript,
  unlisted = false,
  /** The gateway's list of the task's messages, and how to ask for it again. */
  held: { list?: QueuedMessages | null; refresh?: () => Promise<void> } = {},
  admin = false,
) {
  const message = useRequest();
  const cancel = useRequest();
  const now = useRequest();
  const cancelAction = useRef<{ run: string; action: Action } | null>(null);
  const nowAction = useRef<{ run: string; action: Action } | null>(null);
  // The run that Stop went out for while the history still loads: its end comes behind that history, so the button says
  // so till then, or until another run goes.
  const [stopped, setStopped] = useState<string | null>(null);
  // What the person pressed last, and the banner the page showed then: its refusal is the newest news, never an older
  // one's (WEB-U-796).
  const [latest, setLatest] = useState<{
    press: "message" | "stop" | "now";
    banner: Transcript["banner"];
  } | null>(null);
  const prompt = usePrompt(transcript, message, initialMessage, unlisted, {
    opening,
    ...(held.list !== undefined && { list: held.list }),
    admin,
  });
  // The last press of Try again while nothing says that its message arrived. Its turn in the journal does, also when the
  // answer to the press never came: the same words are another message from then on (WEB-U-914). Of any other message the
  // words still stand in the box, or its record over it: pressed once more they are the same message (WEB-U-919).
  const sent = useRef<{
    key: string;
    one: Unanswered;
    after: number | null;
    text: string;
  } | null>(null);
  useEffect(() => {
    const press = sent.current;
    if (!press || press.after === null) return;
    // From the end back to the press: what came since, never the whole task.
    for (let place = transcript.items.length - 1; place >= 0; place -= 1) {
      const item = transcript.items[place]!;
      if (item.kind !== "user") continue;
      if (Number(item.id.slice("user-".length)) <= press.after) return;
      if (turnPast(item, press.after) && item.text === press.text) {
        arrived(press.key, press.one);
        sent.current = null;
        return;
      }
    }
  }, [transcript.items]);
  const t = useT();
  // What says that a Stop failed loads while the line is there (left-behind.ts).
  const runs = transcript.run.status === "running";
  useEffect(() => {
    if (runs) late().catch(() => undefined);
  }, [runs]);
  /**
   * A retry of the same text and files reuses the action's key; anything else is a new intent. `anew`: the button always
   * sends these words, so they are another message once the first ones stand in the task.
   */
  async function send(
    text: string,
    attachments: readonly string[] = [],
    again = false,
    anew = false,
  ): Promise<boolean> {
    const key = messageKey(id, text, attachments);
    // After a failed run the same words are another message, but not at a second press while the first is on its way.
    const before = unanswered.get(key);
    const one: Unanswered =
      before && (before.going || !prompt.failed) ? before : { going: 0 };
    one.going++;
    unanswered.delete(key);
    unanswered.set(key, one);
    const next = prompt.begin(text, again);
    if (anew) sent.current = { key, one, after: next.after, text };
    late().catch(() => undefined);
    setLatest({ press: "message", banner: transcript.banner });
    const earlier = one.action;
    const make = () =>
      api.message(
        id,
        attachments.length ? { text, attachments: [...attachments] } : { text },
      );
    const attempt = async () => {
      const response = await deliver(one, earlier, make, message.left);
      if (response.executionStatus === "failed")
        throw new ApiError(
          503,
          "sandbox_failed",
          "The environment could not start. Retry your message.", // copy-lint: not user copy
        );
      answered(key, one);
      return response;
    };
    const result = await message.run(attempt);
    if (!result.ok) {
      const { error } = result;
      if (error && message.left())
        void late().then(
          ({ giveBack }) =>
            giveBack(
              key,
              one,
              error,
              attempt,
              t,
              text,
              attachments.length > 0,
              id,
            ),
          () => givenUp(key, one, error),
        );
      else givenUp(key, one, error);
      // The gateway has it, and lists it as not sent (GW-I-322).
      return keptUnstarted(error);
    }
    // Held for the running run (GW-I-129): the composer lists it until it goes out; no waiting bubble meanwhile.
    if (result.value.held) {
      onHeld?.({
        id: result.value.message_id,
        text,
        attachments: [...attachments],
      });
      prompt.held(next);
      return true;
    }
    // Sent before the page knew how far the task had come: the list says whether a run took it (WEB-U-830).
    if (next.after === null)
      void held.refresh?.().finally(() => prompt.asked(next));
    return prompt.accepted(next, result.value.message_id);
  }
  /**
   * Stops the run that goes. While a task's history still loads, the transcript's run is an old one passing by, and a
   * cancel for that does nothing: the task's record names the one that goes (WEB-U-617).
   */
  async function end(
    name: "composer.stop" | "composer.stopAndSendNow",
    request: typeof cancel,
    last: typeof cancelAction,
    action: (run: string) => Action,
  ): Promise<string | null | false> {
    const { run } = transcript;
    if (!opening && (!run.id || run.status !== "running")) return false;
    setLatest({
      press: request === cancel ? "stop" : "now",
      banner: transcript.banner,
    });
    const result = await request.run(async (): Promise<string | null> => {
      const goes = opening ? (await api.conversation(id)).run_id : run.id;
      if (!goes) return null;
      if (last.current?.run !== goes)
        last.current = { run: goes, action: action(goes) };
      await last.current.action.execute();
      // Send now starts the next run, which can be stopped at once. A Stop that was answered is done with: pressed again,
      // the run went on, and the first press's key would only get the first answer again (WEB-U-753).
      if (request === cancel) {
        setStopped(goes);
        last.current = null;
      }
      return goes;
    });
    if (!result.ok && result.error && request.left())
      void late().then(
        ({ sayLeft }) => sayLeft(id, name, result.error, t),
        () => undefined,
      );
    // The run it asked to stop, or null when none went; false when it wasn't done. Stop and send now then says what
    // happened once that run's end is known (WEB-U-648).
    return result.ok ? result.value : false;
  }
  const stop = async () => {
    await end("composer.stop", cancel, cancelAction, (run) =>
      api.cancel(id, run),
    );
  };
  /**
   * Stop and send now: the run stops, and the messages waiting behind it go out as the next turn; answers the run it
   * asked to stop (null when none went), or false when it wasn't done.
   */
  const sendNow = () =>
    end("composer.stopAndSendNow", now, nowAction, (run) =>
      api.sendNow(id, run),
    );
  const refusals = {
    message: message.error,
    stop: cancel.error,
    now: now.error,
  };
  const newest = latest && refusals[latest.press];
  // While the run it was for goes on, and no newer banner came.
  const stopRefused =
    newest &&
    latest.press !== "message" &&
    (runs || opening !== undefined) &&
    (transcript.banner === null || transcript.banner === latest.banner)
      ? {
          name:
            latest.press === "stop"
              ? ("composer.stop" as const)
              : ("composer.stopAndSendNow" as const),
          error: newest,
        }
      : null;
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
    error: newest ?? message.error ?? cancel.error ?? now.error,
    /** A Stop's or a Send now's refusal, while it is the newest and the run goes on (WEB-U-796). */
    stopRefused,
    /** The message request's own failure, never a Stop's or a Send now's (WEB-U-658). */
    refused: message.error,
  };
}
