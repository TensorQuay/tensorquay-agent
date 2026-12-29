"use client";

import { useQueries, useQueryClient, type Query } from "@tanstack/react-query";
import { useCallback, useMemo } from "react";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import type { RunChanges } from "../protocol/generated/api";
import type { ChangedFiles, Transcript } from "../transcript/types";

import { filesRetry } from "./file-errors";

/** The gateway keeps this many snapshots per workspace ([files] snapshots_kept default). */
const RECENT_RUNS = 20;
const closed = (data: RunChanges | undefined) => data?.live === false;
/** Answers that say a run's changes aren't there for this reader; any other failure left them unread (WEB-U-824). */
const NOT_THERE: ReadonlySet<string> = new Set([
  "changes_unavailable",
  "not_found",
  "files_unavailable",
  "forbidden",
  "workspace_editor_needed",
]);
const unread = (error: unknown) =>
  !!error && !(error instanceof ApiError && NOT_THERE.has(error.code));
/**
 * In place of the paths: no path holds a control character of these. One that is being read and one that wasn't recorded
 * look the same to a person, so they are one: a page of a long task would else draw its whole transcript again at each of
 * its answers that nothing was recorded (WEB-U-842).
 */
const STATES = {
  "\u0003": "unread",
  "\u0004": "unknown",
} as const;
const isState = (paths: string): paths is keyof typeof STATES =>
  paths in STATES;
type Entry = [run: string, files: ChangedFiles[string]];

/**
 * Which files each finished run changed, from its recorded changes: shell writes count too. One whose changes are
 * being read, couldn't be, or weren't recorded says that instead: its turn then counts only what its own file calls
 * wrote, and never that nothing changed (WEB-U-824). The turn adds the files its own calls wrote to these paths
 * (WEB-U-365).
 * Shares the Changes tab's cache. Bounded: only the latest runs are asked, as the gateway keeps
 * no older snapshots, and a closed run's answer (`live: false`) never changes, so it is fetched once.
 */
export function useChangedFiles(
  conversationId: string,
  transcript: Transcript,
): ChangedFiles {
  const finished = Object.entries(transcript.runs)
    .filter(([, run]) => run.status !== "running")
    .map(([id]) => id);
  const runs = finished.slice(-RECENT_RUNS);
  const results = useQueries({
    queries: runs.map((run) => ({
      queryKey: ["changes", conversationId, run],
      queryFn: ({ signal }: { signal: AbortSignal }) =>
        api.runChanges(conversationId, run, signal),
      ...filesRetry,
      staleTime: (query: Query<RunChanges>) =>
        closed(query.state.data) ? Infinity : 30_000,
      // Those that couldn't be read wait for their turn (ask-again, WEB-U-825): a page has one for each answer.
      refetchOnWindowFocus: (query: Query<RunChanges>) =>
        query.state.status !== "error" && !closed(query.state.data),
    })),
  });
  // The same object while the counts are the same, so the transcript isn't re-rendered for nothing (WEB-U-151).
  const older = finished.length - runs.length;
  const counts = finished
    .map((run, index) => {
      const result = results[index - older];
      // None found by a look that stopped at its bound (a very large workspace) isn't none.
      if (result?.data?.truncated && result.data.files.length === 0)
        return `${run}\u0000\u0004`;
      if (result?.data)
        return `${run}\u0000${result.data.files.map((file) => file.path).join("\u0002")}`;
      // Asked again after a failure, it is pending once more: still unread, so its line and button stay.
      if (
        unread(result?.error) ||
        (result?.isPending && result.errorUpdateCount)
      )
        return `${run}\u0000\u0003`;
      return `${run}\u0000\u0004`;
    })
    .join("\u0001");
  return useMemo(
    () =>
      Object.fromEntries(
        counts
          ? counts.split("\u0001").map((entry): Entry => {
              const [run = "", paths = ""] = entry.split("\u0000");
              if (isState(paths)) return [run, STATES[paths]];
              return [run, paths ? paths.split("\u0002") : []];
            })
          : [],
      ),
    [counts],
  );
}

/** Reads one run's changes again, for its turn's Try again; resolves once they came or failed again (WEB-U-824). */
export function useReadChanges(conversationId: string) {
  const cache = useQueryClient();
  return useCallback(
    (run: string) =>
      cache.refetchQueries({
        queryKey: ["changes", conversationId, run],
        exact: true,
      }),
    [cache, conversationId],
  );
}
