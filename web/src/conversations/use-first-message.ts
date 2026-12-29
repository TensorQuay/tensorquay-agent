"use client";

import { useQueryClient } from "@tanstack/react-query";
import { useRouter } from "next/navigation";
import { useRef, useState } from "react";
import { flushSync } from "react-dom";

import type { Action, MessageResult } from "../api/action";
import { api, ApiError } from "../api/client";
import { useRequest } from "../api/use-request";
import { useT } from "../i18n/I18nProvider";
import type { Conversation, Profile } from "../protocol/generated/api";
import { boxHasFocus, carriedFocusKey } from "../transcript/carried-focus";
import {
  answered,
  deliver,
  givenUp,
  messageKey,
  unanswered,
  type Unanswered,
} from "../transcript/unanswered";
import type { FirstMessage } from "../transcript/use-prompt";
import { late as keeping } from "../unsent/boxes";

import { firstTitle } from "./first-title";
import "../i18n/deferred-catalogue";
import "./start-catalogue";

let sends = 0;
/** The gateway took nothing of the message, and its sender is still signed in to a task that is there. */
const refused = (error: unknown) =>
  error instanceof ApiError &&
  error.status >= 400 &&
  error.status < 500 &&
  error.status !== 401 &&
  error.status !== 404;
const late = () => import("../transcript/left-behind");

type Intent = {
  text: string;
  /** The held files' paths once they are uploaded to the new task (§3 step 1b). */
  paths?: string[];
  route: string;
  template: string;
  workspace: string;
  profile: string;
  level: string | null;
  create: Action<Conversation>;
  conversation?: Conversation;
  send?: Action<MessageResult>;
  /** The task may hold the message: a press had no clear answer, or was taken and its environment didn't start. */
  held?: boolean;
};

/** Whether the agent profile chosen for the task was deleted: for the gateway, a reference that names nothing. */
export const goneProfile = (error: ApiError) =>
  error.code === "unknown_reference" &&
  error.details.some(({ field }) => field === "profile");

/** Owns create and send separately; an explicit retry reuses every uncertain request's key. */
export function useFirstMessage(
  route: string,
  template: string,
  /** A chosen workspace; "" creates a new one with the task. */
  workspace = "",
  /** A chosen profile (ADR-0012); the fields it sets are not sent, since the profile sets them. */
  profile: (Pick<Profile, "id"> & Partial<Profile>) | null = null,
  /** A level other than the route's default (ADR-0047); null sends none, so the task starts on the default. */
  level: string | null = null,
) {
  const cache = useQueryClient();
  const t = useT();
  const router = useRouter();
  const request = useRequest();
  const intent = useRef<Intent | null>(null);
  const [text, setText] = useState<string | null>(null);
  // The box the text belongs to if the page is loaded again before the message is on its way (boxes.ts).
  const [making, setMaking] = useState<string | null>(null);
  async function send(
    message: string,
    /** Uploads the held files to the task once it exists; null when one failed. */
    attach?: (
      conversationId: string,
      workspaceId: string,
    ) => Promise<string[] | null>,
    /** A focused Retry pressed it, whose focus the box takes while it is sent (WEB-U-591): as if the box had it. */
    handed = false,
  ): Promise<boolean> {
    // At Enter: the box's focus goes on to the task page's box (WEB-U-579), only if it had it.
    const focused = handed || boxHasFocus();
    setText(message);
    late().catch(() => undefined);
    // While it stands, the message is asked for again: Sign out takes it away.
    const key = `new ${++sends}`; // copy-lint: not user copy
    const open: Unanswered = { going: 1 };
    unanswered.set(key, open);
    const earlier = intent.current?.send;
    const go = async () => {
      if (
        !intent.current ||
        intent.current.text !== message ||
        intent.current.route !== route ||
        intent.current.template !== template ||
        intent.current.workspace !== workspace ||
        intent.current.profile !== (profile?.id ?? "") ||
        intent.current.level !== level
      )
        intent.current = {
          text: message,
          route,
          template,
          workspace,
          profile: profile?.id ?? "",
          level,
          create: api.createConversation({
            title: firstTitle(message),
            ...(profile ? { profile: profile.id } : {}),
            ...(profile?.model_route ? {} : { model_route: route }),
            ...(profile?.template ? {} : { template }),
            ...(workspace ? { workspace_id: workspace } : {}),
            ...(level && !profile?.reasoning_level
              ? { reasoning_level: level }
              : {}),
          }),
        };
      const current = intent.current;
      try {
        current.conversation ??= await current.create.execute();
      } catch (error) {
        // The chosen environment or profile can't be used now: refresh its list (ADR-0032, ADR-0012).
        if (
          error instanceof ApiError &&
          ["template_unavailable", "unknown_template"].includes(error.code)
        )
          void cache.invalidateQueries({ queryKey: ["templates"] });
        if (
          error instanceof ApiError &&
          (error.code === "profile_unusable" || goneProfile(error))
        )
          void cache.invalidateQueries({ queryKey: ["profiles"] });
        if (error instanceof ApiError && error.code === "model_gone")
          void cache.invalidateQueries({ queryKey: ["models"] });
        throw error;
      }
      const conversation = current.conversation;
      setMaking(`task:${conversation.id}`);
      if (attach && current.paths === undefined) {
        const paths = await attach(conversation.id, conversation.workspace_id);
        // The web's own words, not a gateway code: its message is what the failed prompt shows.
        if (paths === null) throw new Error(t("failure.upload"));
        current.paths = paths;
      }
      const make = () =>
        api.message(
          conversation.id,
          current.paths?.length
            ? { text: message, attachments: current.paths }
            : { text: message },
        );
      current.send ??= make();
      // From here it may arrive: a tab in the background keeps it no longer (WEB-U-623).
      flushSync(() => setMaking(null));
      void keeping().then(
        ({ dropFirst }) => dropFirst(`task:${conversation.id}`),
        () => undefined,
      );
      // Sent again from the new task's own box without a clear answer, it is the same message.
      const sent = messageKey(conversation.id, message, current.paths ?? []);
      const one: Unanswered = { action: current.send, going: 1 };
      unanswered.delete(sent);
      if (unanswered.has(key)) unanswered.set(sent, one);
      const response = await deliver(one, earlier, make, request.left).catch(
        (error: unknown) => {
          // The one that went out last is the one to ask for again.
          if (one.action) current.send = one.action;
          givenUp(sent, one, error);
          // Refused while its person is here, the task has nothing in it and never will: it goes, and the next press makes
          // another (WEB-U-802). Once they left, the text is in this task's box (WEB-U-626). A refusal says nothing about
          // an earlier press, whose message the task may hold: then it stays.
          if (!refused(error)) current.held = true;
          else if (!current.held && !request.left()) {
            intent.current = null;
            void api
              .deleteConversation(conversation.id)
              .catch(() => undefined)
              .then(() => {
                void cache.invalidateQueries({ queryKey: ["conversations"] });
                void cache.invalidateQueries({ queryKey: ["workspaces"] });
              });
          }
          throw error;
        },
      );
      answered(sent, one);
      if (response.executionStatus === "failed") {
        current.held = true;
        delete current.send;
        throw new ApiError(
          503,
          "sandbox_failed",
          "The environment could not start. Retry your message to start it again.", // copy-lint: not user copy
        );
      }
      cache.setQueryData(["conversation", conversation.id], conversation);
      cache.setQueryData<FirstMessage>(["first-message", conversation.id], {
        id: response.message_id,
        text: message,
      });
      void cache.invalidateQueries({ queryKey: ["conversations"] });
      void cache.invalidateQueries({ queryKey: ["workspaces"] });
      unanswered.delete(key);
      return conversation;
    };
    setMaking("new");
    const result = await request.run(go);
    setMaking(null);
    if (!result.ok && result.error && request.left())
      void late()
        .then(
          ({ giveBack }) =>
            giveBack(
              key,
              open,
              result.error,
              go,
              t,
              message,
              attach !== undefined,
              () => intent.current?.conversation?.id,
            ),
          () => undefined,
        )
        .finally(() => unanswered.delete(key));
    else unanswered.delete(key);
    if (!result.ok || request.left()) return result.ok;
    // Still focused once it is sent: the person didn't move away meanwhile.
    if (focused && boxHasFocus())
      cache.setQueryData(carriedFocusKey(result.value.id), Date.now());
    router.push(`/c/${encodeURIComponent(result.value.id)}`, { scroll: false });
    return true;
  }
  return { send, text, making, pending: request.pending, error: request.error };
}
