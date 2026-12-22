"use client";

import { onlineManager, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useSyncExternalStore } from "react";

import { api } from "../api/client";
import { onReach, reachNow } from "../api/reach";
import { REQUEST_TIMEOUT_MS } from "../api/transport";
import { useT } from "../i18n/I18nProvider";
import { toastStore } from "../ui/toast-store";

/** While nothing answers, how often the app asks by itself, so the notice needs no press and goes once one does. */
const ASK_EVERY_MS = 3_000;

/**
 * Says once, for the whole app, that the server hasn't answered for a while, and offers a reload (WEB-U-629): only a
 * page load lets the browser show what is wrong, such as a certificate it doesn't trust. Not while the browser itself
 * is offline, when a reload would lose the page for nothing. Once the server answers, what a cut left unread is read
 * again by itself (WEB-U-711).
 */
export function Unreachable() {
  const t = useT();
  const client = useQueryClient();
  // Its code comes with the first return, as few pages ever need it. Not with the cut itself, which may take it too; a
  // load that fails is tried at the next return.
  useEffect(() => {
    let stop: (() => void) | undefined;
    let left = false;
    const stopReach = onReach(() => {
      if (reachNow() !== "answers" || stop) return;
      void import("../api/ask-again").then(
        ({ askAgain }) => {
          if (!left) stop ??= askAgain(client);
        },
        () => undefined,
      );
    });
    return () => {
      left = true;
      stopReach();
      stop?.();
    };
  }, [client]);
  const reach = useSyncExternalStore(onReach, reachNow, () => "answers");
  const online = useSyncExternalStore(
    (listener) => onlineManager.subscribe(listener),
    () => onlineManager.isOnline(),
    () => true,
  );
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
  const said = reach === "lost" && online;
  useEffect(() => {
    if (!said) return;
    const id = toastStore.push({
      tone: "error",
      message: t("error.serverLost"),
      action: {
        label: t("error.reloadPage"),
        onClick: () => window.location.reload(),
      },
    });
    return () => toastStore.dismiss(id);
  }, [said, t]);
  return null;
}
