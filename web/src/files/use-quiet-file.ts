import {
  useQuery,
  useQueryClient,
  type QueryState,
} from "@tanstack/react-query";
import { useCallback, useEffect, useSyncExternalStore } from "react";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { fileContent } from "../api/previews";
import type { FileContent } from "../protocol/generated/api";

import { filesRetry } from "./file-errors";
import { isAsleep, refusesTheWord } from "./page-asks";

const isGone = (error: unknown) =>
  error instanceof ApiError &&
  (error.code === "not_found" || error.code === "path_invalid");

const quietKey = (conversationId: string, path: string, turn: string) => [
  "file",
  conversationId,
  path,
  "quiet",
  turn,
];

/**
 * A file the page shows by itself: its size, version and time, read only while that wakes no sandbox. What it reads goes
 * to the Files panel's preview too, and what the panel read serves here: after a press on a sleeping task's file, the
 * file shows without another read. The two never share one query, so this read's gentler question can't answer for the
 * panel's, nor the panel's wake a sandbox for the page. `turn` names the state of the task the file is read for: a new one
 * reads it again. Out of sight it keeps what it has, and what became old meanwhile is read once it is `inSight` again: a
 * run's start and end read every file that a long task ever showed (WEB-U-918).
 */
export function useQuietFile(
  conversationId: string,
  path: string,
  {
    near,
    inSight = true,
    turn = "",
  }: { near: boolean; inSight?: boolean; turn?: string },
): { file: FileContent | undefined; error: unknown; gone: boolean } {
  const cache = useQueryClient();
  const read = useQuery({
    queryKey: quietKey(conversationId, path, turn),
    queryFn: async ({ signal }) => {
      const read = (ifAwake: boolean) =>
        fileContent(api, conversationId, path, signal, ifAwake);
      const file = await read(true).catch((error: unknown) => {
        // The page can be newer than its gateway for a while (WEB-U-837).
        if (refusesTheWord(error)) return read(false);
        throw error;
      });
      cache.setQueryData(["file", conversationId, path], file);
      return file;
    },
    enabled: ({ state }) => near && (inSight || !state.isInvalidated),
    // Read again when the Files panel refreshes it, not on every focus of the window.
    staleTime: Infinity,
    ...filesRetry,
  });
  // The cache calls each failed read old. An answer isn't: of a file that is gone, or whose environment sleeps, scrolling
  // asks nothing by itself. A read that got none, as the line was gone, is made up for later (WEB-U-922).
  const { errorUpdatedAt } = read;
  const answered = isGone(read.error) || isAsleep(read.error);
  useEffect(() => {
    if (errorUpdatedAt && answered)
      cache
        .getQueryCache()
        .find({ queryKey: quietKey(conversationId, path, turn), exact: true })
        ?.setState({ isInvalidated: false });
  }, [cache, conversationId, path, turn, errorUpdatedAt, answered]);
  const opened = useSyncExternalStore<QueryState<FileContent> | undefined>(
    useCallback(
      (changed: () => void) => cache.getQueryCache().subscribe(changed),
      [cache],
    ),
    () => cache.getQueryState<FileContent>(["file", conversationId, path]),
    () => undefined,
  );
  // The newest word counts: a file deleted since the panel showed it is gone here too.
  const gone =
    isGone(opened?.error) ||
    (isGone(read.error) && read.errorUpdatedAt >= (opened?.dataUpdatedAt ?? 0));
  const file = gone ? undefined : (opened?.data ?? read.data);
  return {
    file,
    error: file ? null : (read.error ?? opened?.error ?? null),
    gone,
  };
}
