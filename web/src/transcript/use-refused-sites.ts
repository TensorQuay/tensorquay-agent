import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef } from "react";

import { api } from "../api/client";
import type { TaskEgressRefusal } from "../protocol/generated/api";

import type { Transcript } from "./types";

/** The most pages of refused sites a task page reads (100 rows each). */
export const REFUSED_PAGES = 10;

/** How long after a live refusal the rows are read again: a command that tries many sites makes one read, not one each. */
export const READ_AGAIN_MS = 250;

const NONE: readonly TaskEgressRefusal[] = [];

/** The task's refused sites, every page up to {@link REFUSED_PAGES}, newest first as the gateway lists them. */
export async function readRefusedSites(
  id: string,
  signal?: AbortSignal,
): Promise<TaskEgressRefusal[]> {
  const rows: TaskEgressRefusal[] = [];
  let before: string | null = null;
  for (let page = 0; page < REFUSED_PAGES; page++) {
    const { items, next }: { items: TaskEgressRefusal[]; next: string | null } =
      await api.egressRefusals(id, before, signal);
    rows.push(...items);
    if (next === null) break;
    before = next;
  }
  return rows;
}

/** What puts the rows in their turns, with their words: it loads with a task's first rows, as most tasks have none. */
let place: typeof import("./stored-refusals").placeRefusedSites | null = null;

/** The transcript with the task's refused sites, each in the turn of its run and once with the live line of the same. */
export function withRefusedSites(
  transcript: Transcript,
  rows: readonly TaskEgressRefusal[],
): Transcript {
  return place && rows.length > 0 ? place(transcript, rows) : transcript;
}

/**
 * The sites refused to the task's commands, also while no page was open. Read once per task, after a dropped stream (see
 * LiveConversation) and after a live refusal, whose frame doesn't say why. Where they can't be read (an older gateway, a
 * server problem) the live lines stay as they are.
 */
export function useRefusedSites(
  id: string,
  told: Transcript["egress"],
): readonly TaskEgressRefusal[] {
  const cache = useQueryClient();
  const query = useQuery({
    queryKey: ["egress-refusals", id],
    queryFn: async ({ signal }) => {
      const rows = await readRefusedSites(id, signal);
      if (rows.length > 0)
        place = (await import("./stored-refusals")).placeRefusedSites;
      return rows;
    },
    retry: false,
    staleTime: Infinity,
  });
  const seen = useRef(told);
  useEffect(() => {
    if (seen.current === told) return;
    const timer = setTimeout(() => {
      seen.current = told;
      void cache.invalidateQueries({ queryKey: ["egress-refusals", id] });
    }, READ_AGAIN_MS);
    return () => clearTimeout(timer);
  }, [told, cache, id]);
  return query.data ?? NONE;
}
