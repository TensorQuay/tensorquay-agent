"use client";

import { useSyncExternalStore } from "react";

/** A phone's width, as the stylesheets have it. */
export const NARROW = "(max-width: 767px)";

/** Whether the screen is a phone's (UI-GUIDELINES §7), for what differs there by more than its style. */
export function useNarrow() {
  return useSyncExternalStore(
    (listener) => {
      if (typeof matchMedia !== "function") return () => undefined;
      const media = matchMedia(NARROW);
      media.addEventListener("change", listener);
      return () => media.removeEventListener("change", listener);
    },
    () => typeof matchMedia === "function" && matchMedia(NARROW).matches,
    () => false,
  );
}
