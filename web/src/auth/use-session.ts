"use client";

import { useQuery } from "@tanstack/react-query";

import { api } from "../api/client";
import { cutReadDelay, retryCutRead, retryPassing } from "../api/retry";

/** How soon a failed check that held an earlier answer is asked again (WEB-U-677). */
const AGAIN_MS = 5_000;

/** Shares authenticated identity between protected pages and the account control. */
export function useSession(enabled = true) {
  return useQuery({
    queryKey: ["session"],
    queryFn: async ({ signal, client }) => {
      const me = await api.me(signal);
      const was = client.getQueryData<typeof me>(["session"]);
      if (!was || was.id === me.id) return me;
      // WEB-U-657: another tab has signed in as someone else. What this page holds is the first person's, so it loads
      // anew, and stays theirs until it has gone.
      window.location.reload();
      return was;
    },
    enabled,
    staleTime: 60_000,
    // WEB-U-557: a read the browser cut is tried again; a refusal (signed out) says so at once.
    retry: retryCutRead,
    retryDelay: cutReadDelay,
    // WEB-U-677: a check that failed after an earlier answer, with a fault that passes (the server away a moment), is
    // asked again by itself, as the pages that wait on it ask nothing while it fails; a refusal stays as it is.
    refetchInterval: (query) =>
      query.state.status === "error" &&
      query.state.data !== undefined &&
      query.state.error !== null &&
      retryPassing(0, query.state.error)
        ? AGAIN_MS
        : false,
  });
}
