import { useQuery } from "@tanstack/react-query";

import { api } from "../api/client";
import { useT } from "../i18n/I18nProvider";

import { clipped } from "./presentation";

/** The holder may start to watch, or stop, while this task waits: read as often as the Workspaces page reads it. */
const POLL_MS = 15_000;

/**
 * What a task waiting for its workspace waits for when the task holding it watches (WEB-U-776): its watchers keep the
 * workspace until they are stopped, so it never just "finishes". Undefined otherwise, and while unread: the general
 * words stand.
 */
export function useWorkspaceWatched(
  workspaceId: string,
  waits: boolean,
): string | undefined {
  const t = useT();
  const { data } = useQuery({
    queryKey: ["workspace-holder", workspaceId],
    queryFn: ({ signal }) => api.workspace(workspaceId, signal),
    enabled: waits,
    retry: false,
    refetchInterval: POLL_MS,
  });
  const lease = waits ? data?.lease : null;
  if (!lease?.watching) return undefined;
  // A title only for the reader's own task: tasks are private.
  return lease.title
    ? t("composer.workspaceWatched", { task: clipped(lease.title) })
    : t("composer.workspaceWatchedOther");
}
