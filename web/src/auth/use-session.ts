"use client";

import { useQuery } from "@tanstack/react-query";

import { api } from "../api/client";
import { cutReadDelay, retryCutRead } from "../api/retry";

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
  });
}
