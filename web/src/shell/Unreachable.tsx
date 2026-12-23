"use client";

import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect } from "react";

import { api, ApiError } from "../api/client";
import { onReach, reachNow } from "../api/reach";
import { REQUEST_TIMEOUT_MS } from "../api/transport";
import { useOutOfReach, useReach } from "../api/use-reach";
import { useT } from "../i18n/I18nProvider";
import { toastStore } from "../ui/toast-store";

/** While nothing answers, how often the app asks by itself, so the notice needs no press and goes once one does. */
const ASK_EVERY_MS = 3_000;

/**
 * Says once, for the whole app, that the server hasn't answered for a while, and offers a reload (WEB-U-629): only a
 * page load lets the browser show what is wrong, such as a certificate it doesn't trust. A page the browser cut off while
 * its stream goes on is told so, sooner and in words of its own (WEB-U-728). Once the server answers, what a cut left
 * unread is read again by itself (WEB-U-711).
 */
export function Unreachable() {
  const t = useT();
  const client = useQueryClient();
  // Its code comes with the first return, as few pages ever need it. Not with the cut itself, which may take it too; a
  // load that fails is tried at the next return.
  useEffect(() => {
    let stop: (() => void) | undefined;
    let left = false;
    const ask = () => {
      if (reachNow() !== "answers" || stop) return;
      void import("../api/ask-again").then(
        ({ askAgain }) => {
          if (!left) stop ??= askAgain(client);
        },
        () => undefined,
      );
    };
    const stopReach = onReach(ask);
    // A server that is away behind its proxy answers all the same, so nothing returns: its 502 to 504 is the sign
    // (WEB-U-743).
    const stopCache = client.getQueryCache().subscribe(({ query }) => {
      const error: unknown = query.state.error;
      if (error instanceof ApiError && error.status >= 502) ask();
    });
    return () => {
      left = true;
      stopReach();
      stopCache();
      stop?.();
    };
  }, [client]);
  const reach = useReach();
  const out = useOutOfReach();
  useQuery({
    queryKey: ["reach"],
    // Whether anything answers, not who it is: the plain limit, so the notice doesn't wait for the account answer's.
    queryFn: ({ signal }) => api.me(signal, REQUEST_TIMEOUT_MS),
    enabled: reach !== "answers",
    refetchInterval: ASK_EVERY_MS,
    retry: false,
    staleTime: 0,
    gcTime: 0,
  });
  useEffect(() => {
    if (!out) return;
    const id = toastStore.push({
      tone: "error",
      message: t(out === "cutOff" ? "error.pageCutOff" : "error.serverLost"),
      action: {
        label: t("error.reloadPage"),
        onClick: () => window.location.reload(),
      },
    });
    return () => toastStore.dismiss(id);
  }, [out, t]);
  return null;
}
