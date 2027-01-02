"use client";

import {
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";

import { api, ApiError } from "../api/client";
import { passingDelay, retryPassing } from "../api/retry";
import type { MessageKey } from "../i18n/translate";
import type { QueuedMessage, QueuedMessages } from "../protocol/generated/api";

import type { Transcript } from "./types";
import { standing, type Standing } from "./untaken";

/**
 * Whether a listed message is the gateway's own turn for an agent team's reader, not a person's message: a team's wake
 * (GW-I-298) or a member's first turn with its lead's brief (GW-I-300). It shows as the gateway's notice and is never
 * offered to cancel, which would withdraw the wake or the brief (WEB-U-387, WEB-U-388).
 */
export const gatewayTurn = (message: QueuedMessage) =>
  Boolean(message.team_wake || message.lead_brief || message.channel_wake);

/**
 * What a remove did (WEB-U-647): the message is no longer waiting (removed, or already gone: 404), it went out before
 * the remove (409 `message_sent`), or the gateway couldn't be asked, and it still waits.
 */
export type RemoveOutcome = "removed" | "sent" | "failed";

/**
 * Lists a message the gateway has just answered as held, then reads the gateway's own list. The message.queue frame that
 * says so comes only after the stream's replay, seconds later on a page still loading; meanwhile the page showed the
 * message nowhere, also when the read was slow or failed (WEB-U-610).
 */
export function listHeld(
  client: QueryClient,
  conversationId: string,
  message: Pick<QueuedMessage, "id" | "text" | "attachments" | "author">,
) {
  const queryKey = ["held", conversationId];
  client.setQueryData<QueuedMessages>(queryKey, (list) =>
    list?.items.some((item) => item.id === message.id)
      ? list
      : {
          ...list,
          items: [
            ...(list?.items ?? []),
            { ...message, created_at: new Date().toISOString(), state: "held" },
          ],
        },
  );
  void client.invalidateQueries({ queryKey });
}

/** Reads again when `value` comes to say something else than nothing, or another thing, and `when` holds. */
function useBegins(
  value: string | boolean | null,
  refresh: () => Promise<void>,
  when = true,
) {
  const last = useRef(value);
  useEffect(() => {
    if (when && value && value !== last.current) void refresh();
    last.current = value;
  }, [refresh, value, when]);
}

const same = (some: QueuedMessage[], others: QueuedMessage[]) =>
  some.length === others.length &&
  some.every((message, index) => message.id === others[index]?.id);

/**
 * The task's messages waiting for its run (GW-I-129), or for a slot (GW-I-173), as the gateway keeps them: read again
 * whenever the stream says they changed (`version`, from message.queue frames) or a send was held. Held ones go out,
 * joined as one turn, when the run ends; a failed or stopped run drops them. Sent ones are the transcript's, not listed
 * here.
 */
export function useHeldMessages(
  conversationId: string,
  transcript: Transcript,
  /** Whether the task's stream is open: message.queue frames are never replayed, so a reconnected tab reads again. */
  live: boolean,
) {
  const { heldVersion: version, sandbox, recovery } = transcript;
  /** Whether the task waits for a slot or for its sandbox to start: its waiting message is then read (GW-I-173). */
  const waitingForSlot = sandbox === "queued" || sandbox === "creating";
  /** The task's latest run, when it failed: the gateway may wake the agent again by itself (WEB-U-811). */
  const failedRun =
    transcript.run.status === "failed" ? transcript.run.id : null;
  const client = useQueryClient();
  const query = useQuery({
    queryKey: ["held", conversationId],
    queryFn: ({ signal }) => api.queuedMessages(conversationId, signal),
    // WEB-U-641: a fault that passes doesn't keep them out of the page until something changes again.
    retry: retryPassing,
    retryDelay: passingDelay,
  });
  /** Reads it at once: while it waits for its next try, a plain refetch of a list never read would only join the wait. */
  const refresh = useCallback(async () => {
    const queryKey = ["held", conversationId];
    await client.cancelQueries({ queryKey });
    await client.invalidateQueries({ queryKey });
  }, [client, conversationId]);
  useEffect(() => {
    if (version > 0) void refresh();
  }, [refresh, version]);
  // A stream that dropped (a network blip, a sleeping laptop) missed changes made meanwhile (GW-I-129).
  useBegins(live, refresh);
  // A task that starts waiting sends no message.queue: its waiting message, which every viewer can cancel, is read then.
  useBegins(waitingForSlot, refresh);
  // One that was handed to a sandbox now lost waits again, and only the list says so (WEB-U-820).
  useBegins(recovery !== null, refresh);
  // Read again for a run that fails while the page is open: a history that is still being read says nothing new.
  useBegins(failedRun, refresh, live);
  const [notice, setNotice] = useState<MessageKey | null>(null);
  // What stands at the transcript's end as of the last render, of this task alone (WEB-U-820).
  const [stood, setStood] = useState<(Standing & { task: string }) | null>(
    null,
  );
  // Cancelled on this page: gone at once and for good, whatever a list read meanwhile still says, and never taken by an
  // event that is still on its way (WEB-U-868). By task, as each counts its messages anew.
  const [gone, setGone] = useState<ReadonlySet<string>>(() => new Set());
  const isGone = useCallback(
    ({ id }: QueuedMessage) => gone.has(`${conversationId}/${id}`),
    [gone, conversationId],
  );
  const list = useMemo(() => {
    const read = query.data ?? null;
    return read?.items.some(isGone)
      ? { ...read, items: read.items.filter((message) => !isGone(message)) }
      : read;
  }, [query.data, isGone]);
  const before =
    stood?.task === conversationId
      ? {
          ...stood,
          messages: stood.messages.filter((message) => !isGone(message)),
        }
      : null;
  const now = standing(list, transcript, before);
  if (now.seq !== before?.seq || !same(now.messages, before?.messages ?? []))
    setStood({ task: conversationId, ...now });
  const waiting = now.messages;
  const items = list?.items ?? [];
  const people = items.filter((message) => !gatewayTurn(message));
  const gatewayWaiting = (marked: (message: QueuedMessage) => boolean) =>
    items.some(
      (message) => marked(message) && message.state === "waiting_for_slot",
    );
  /**
   * Cancels a held message or one waiting for a slot, or dismisses a dropped one; one already claimed for a turn went
   * out (409): a held one was sent, a waiting one had started. Done once the gateway has answered: the page's list says
   * so at once, as reading it again can take several tries (WEB-U-641). Answers what it did, which an edit waits on
   * before it is sent (WEB-U-647).
   */
  async function remove(id: string): Promise<RemoveOutcome> {
    setNotice(null);
    const waited =
      items.find((message) => message.id === id)?.state === "waiting_for_slot";
    let sent = false;
    try {
      await api.cancelQueuedMessage(conversationId, id);
    } catch (error) {
      sent = error instanceof ApiError && error.code === "message_sent";
      if (sent)
        setNotice(waited ? "composer.alreadyStarted" : "composer.alreadySent");
      else if (!(error instanceof ApiError && error.status === 404)) {
        setNotice("composer.heldFailed");
        void refresh();
        return "failed";
      }
    }
    if (!sent) setGone((ids) => new Set(ids).add(`${conversationId}/${id}`));
    // One that went out is still the gateway's, as sent: out of the list it would be a cancelled one (WEB-U-167). No run
    // is known to have taken it, so it keeps its place until the list or its turn says so (WEB-U-835); an older gateway's
    // list doesn't say how far the journal goes, so nothing would tell its turn apart.
    client.setQueryData<QueuedMessages>(
      ["held", conversationId],
      (list) =>
        list && {
          ...list,
          items: sent
            ? list.items.map((item) =>
                item.id === id
                  ? {
                      ...item,
                      state: "sent",
                      ...(list.seq !== undefined && { taken: false }),
                    }
                  : item,
              )
            : list.items.filter((item) => item.id !== id),
        },
    );
    void refresh();
    return sent ? "sent" : "removed";
  }
  return {
    /** The gateway's list once read (null before): one gone from it was cancelled, here or in another tab. */
    listed: list?.items ?? null,
    list,
    // A turn no person typed (a watcher's, another task's: ADR-0042) is never shown as the person's waiting bubble.
    waiting,
    /** Whether the gateway's wake of this team reader waits for a slot or its sandbox (WEB-U-387). */
    wakeWaiting: gatewayWaiting((message) => Boolean(message.team_wake)),
    /** Whether a channel's wake of this member waits for a slot or its sandbox (WEB-U-514). */
    channelWakeWaiting: gatewayWaiting((message) =>
      Boolean(message.channel_wake),
    ),
    /** Whether a member's first turn, with its lead's brief, waits for a slot or its sandbox (WEB-U-388). */
    briefWaiting: gatewayWaiting((message) => Boolean(message.lead_brief)),
    /** How many of the person's waiting messages were queued before the gateway's waiting turn, whose notice goes after
     * them (WEB-U-420): by time, never by the stamps' text, which drops a whole second's fraction. */
    gatewayAt: (() => {
      const turn = items.find(
        (message) =>
          gatewayTurn(message) && message.state === "waiting_for_slot",
      );
      return turn
        ? people.filter(
            (message) =>
              message.state === "waiting_for_slot" &&
              Date.parse(message.created_at) < Date.parse(turn.created_at),
          ).length
        : 0;
    })(),
    held: people.filter(
      (message) => message.state === "held" && !waiting.includes(message),
    ),
    dropped: people.filter((message) => message.state === "dropped"),
    /** A watcher's lines that wait behind a refused run (WEB-U-808): how many, and the newest of them. */
    lines: query.data?.waiting_lines,
    /** When the gateway wakes the agent again by itself, while its latest run is a failed one (WEB-U-811). */
    nextTry: (failedRun && query.data?.next_try_at) || null,
    /** What the gateway has for this agent waits for an environment that didn't start, and goes by itself (WEB-U-950). */
    startsAgain: query.data?.starts_again ?? null,
    /** The last read of it failed, also while it is tried again: until one succeeds, it can't show a message. */
    unreadable: query.failureCount > 0,
    notice,
    remove,
    refresh,
  };
}
