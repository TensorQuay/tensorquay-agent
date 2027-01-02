"use client";

import { useInfiniteQuery } from "@tanstack/react-query";

import { api } from "../api/client";

import { filesRetry } from "./file-errors";
import { readFor } from "./page-asks";

/**
 * Whether the task's workspace has nothing in its top folder: true or false once listed, null while it isn't (or can't
 * be). The Files panel's own query for that folder, so the two share one request and never disagree.
 */
export function useWorkspaceEmpty(
  conversationId: string,
  enabled: boolean,
): boolean | null {
  const root = useInfiniteQuery({
    queryKey: ["files", conversationId, ""],
    queryFn: ({ pageParam, signal }) =>
      readFor(["files", conversationId, ""], signal, (ifAwake) =>
        api.files(conversationId, "", pageParam ?? undefined, signal, ifAwake),
      ),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.next_after,
    ...filesRetry,
    enabled,
  });
  const first = root.data?.pages[0];
  return first ? first.items.length === 0 : null;
}
