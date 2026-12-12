import { keepPreviousData, useQuery } from "@tanstack/react-query";

import { api } from "../api/client";
import type { Watcher } from "../protocol/generated/api";

const NONE: readonly Watcher[] = [];

/**
 * The watchers running in the task's sandbox (ADR-0042), read again whenever `version` changes: the page passes the
 * watcher notices it has seen and its sandbox's state, so a start, an end or the sandbox's end shows at once. Read only
 * once the task has had a watcher (`ever`: the page holds the task's whole history), so other tasks ask nothing. One it
 * can't read shows none; the last list stays while the next is read, so the bar doesn't flicker.
 */
export function useWatchers(
  id: string,
  version: string,
  ever: boolean,
): readonly Watcher[] {
  const query = useQuery({
    queryKey: ["watchers", id, version],
    queryFn: ({ signal }) => api.watchers(id, signal),
    enabled: ever,
    retry: false,
    staleTime: Infinity,
    placeholderData: keepPreviousData,
  });
  return (ever ? query.data?.watchers : undefined) ?? NONE;
}
