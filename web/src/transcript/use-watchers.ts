import { useQuery } from "@tanstack/react-query";
import { useState } from "react";

import { api } from "../api/client";
import { passingDelay, retryPassing } from "../api/retry";
import type { Watcher } from "../protocol/generated/api";

const NONE: readonly Watcher[] = [];

/**
 * The watchers running in the task's sandbox (ADR-0042), read again whenever `version` changes: the page passes the
 * watcher notices it has seen and its sandbox's state, so a start, an end or the sandbox's end shows at once. Read only
 * once the task has had a watcher (`ever`: the page holds the task's whole history), so other tasks ask nothing. The
 * last list stays while the next is read, and when it can't be (WEB-U-641: the bar, with Stop watchers, was gone while
 * they went on running); a fault that passes is tried again. With none read yet, there is none to show.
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
    retry: retryPassing,
    retryDelay: passingDelay,
    staleTime: Infinity,
  });
  const [last, setLast] = useState({ id, watchers: NONE });
  const read = query.data?.watchers;
  if (last.id !== id || (read && read !== last.watchers))
    setLast({ id, watchers: read ?? NONE });
  if (!ever) return NONE;
  return read ?? (last.id === id ? last.watchers : NONE);
}
