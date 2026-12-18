"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useRef } from "react";

import { api } from "../api/client";
import { passingDelay, retryPassing } from "../api/retry";
import type { TeamMessage } from "../protocol/generated/api";

import { readTeam, readTeamMessages } from "./requests";

/** The team's key and its messages' key, by the task the page shows (the lead's or a helper's). */
export const teamKey = (id: string) => ["team", id];
export const teamMessagesKey = (id: string) => ["team-log", id];

/** Reads every message after `after`, page by page, until the gateway says there are no more. */
async function readAfter(id: string, after: number, signal: AbortSignal) {
  const items: TeamMessage[] = [];
  let from = after;
  for (;;) {
    const page = await readTeamMessages(api, id, from, signal);
    items.push(...page.items);
    from = page.items.at(-1)?.seq ?? from;
    if (!page.more || page.items.length === 0) return items;
  }
}

/**
 * A task's agent team and its message log (ADR-0034 S6, WEB-U-229), while the task is in one and teams are on. Read
 * once when the page opens; then `live` (the stream's latest team.changed) says what moved: a higher version reads the
 * team again, a higher last seq reads only the messages after the ones held. A reconnect reads both once. A read that
 * fails in passing is tried again (WEB-U-640).
 */
export function useTeam(
  id: string,
  enabled: boolean,
  live: { version: number; lastSeq: number } | null,
  reconnected: number,
) {
  const cache = useQueryClient();
  const team = useQuery({
    queryKey: teamKey(id),
    queryFn: ({ signal }) => readTeam(api, id, signal),
    enabled,
    retry: retryPassing,
    retryDelay: passingDelay,
  });
  const messages = useQuery({
    queryKey: teamMessagesKey(id),
    queryFn: async ({ signal }) => {
      const held = cache.getQueryData<TeamMessage[]>(teamMessagesKey(id)) ?? [];
      const after = held.at(-1)?.seq ?? 0;
      // Only messages past the last one held: a read that overlaps another (a retry and a change at once) or a page
      // that repeats one never shows a message twice (WEB-U-229).
      const fresh = (await readAfter(id, after, signal)).filter(
        (message) => message.seq > after,
      );
      return fresh.length ? [...held, ...fresh] : held;
    },
    enabled,
    retry: retryPassing,
    retryDelay: passingDelay,
  });
  const version = team.data?.version;
  const held = messages.data?.at(-1)?.seq ?? 0;
  const { refetch: rereadTeam } = team;
  const { refetch: rereadMessages } = messages;
  const changed = live ? `${live.version}:${live.lastSeq}` : null;
  // The change a failed log was last read again for, by what it said: the object may be new at every render.
  const answered = useRef<string | null>(null);
  const liveVersion = live?.version;
  const liveSeq = live?.lastSeq;
  useEffect(() => {
    if (!enabled || liveVersion === undefined || liveSeq === undefined) return;
    if (version !== undefined && liveVersion > version) void rereadTeam();
    // After a read that failed, any change reads the log again, once: without end, it was read without a pause for as
    // long as it failed (WEB-U-640).
    const again = messages.isError && answered.current !== changed;
    if (again) answered.current = changed;
    if ((messages.isSuccess && liveSeq > held) || again) void rereadMessages();
  }, [
    enabled,
    liveVersion,
    liveSeq,
    changed,
    version,
    held,
    messages.isSuccess,
    messages.isError,
    rereadTeam,
    rereadMessages,
  ]);
  // Frames sent while the stream was down are never replayed: read both once on the way back.
  useEffect(() => {
    if (!enabled || reconnected === 0) return;
    void rereadTeam();
    void rereadMessages();
  }, [enabled, reconnected, rereadTeam, rereadMessages]);
  // Try again reads at once: a plain refetch would only join the wait before the next try.
  const tryTeam = useCallback(async () => {
    await cache.cancelQueries({ queryKey: teamKey(id) });
    await rereadTeam();
  }, [cache, id, rereadTeam]);
  const tryMessages = useCallback(async () => {
    await cache.cancelQueries({ queryKey: teamMessagesKey(id) });
    await rereadMessages();
  }, [cache, id, rereadMessages]);
  // Said from the second failure on, while it goes on trying: one short fault isn't worth a word.
  const unread = (read: { isError: boolean; failureCount: number }) =>
    read.isError || read.failureCount > 1;
  return {
    team,
    messages,
    teamUnread: unread(team),
    messagesUnread: unread(messages),
    tryTeam,
    tryMessages,
  };
}
