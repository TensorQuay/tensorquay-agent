"use client";

import { useQuery } from "@tanstack/react-query";

import { api } from "../api/client";
import { cutReadDelay, retryCutRead } from "../api/retry";

/** Shares authenticated identity between protected pages and the account control. */
export function useSession(enabled = true) {
  return useQuery({
    queryKey: ["session"],
    queryFn: ({ signal }) => api.me(signal),
    enabled,
    staleTime: 60_000,
    // WEB-U-557: a read the browser cut is tried again; a refusal (signed out) says so at once.
    retry: retryCutRead,
    retryDelay: cutReadDelay,
  });
}
