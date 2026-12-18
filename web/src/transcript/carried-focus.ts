import { useQueryClient } from "@tanstack/react-query";
import { useCallback, useEffect, useState } from "react";

/**
 * New task's box hands its keyboard focus to the task page's box across the navigation the app makes after a first
 * message (WEB-U-579; the owner's rule, keep the focus unless the person moves away, decided for every waiting state on
 * 15 Dec 2026). A time in the query cache, keyed by the task: set only when the box had the focus at Enter and still
 * has it once the message is sent; read once by the task page, so a reload, Back or a later visit never pulls the focus.
 */
export function carriedFocusKey(conversation: string) {
  return ["composer-focus", conversation] as const;
}

/** Whether the composer's box has the keyboard's focus. */
export function boxHasFocus(): boolean {
  const active = document.activeElement;
  return (
    active instanceof HTMLTextAreaElement &&
    active.closest(".composer") !== null
  );
}

/** The arriving box may take the focus only while nothing has it (it rests on the page): anything the person focused
 * during the navigation keeps it. */
export function focusFree(): boolean {
  if (typeof document === "undefined") return false;
  const active = document.activeElement;
  return active === null || active === document.body;
}

/** How long a carried focus waits for its task page: a navigation the person overtook leaves an older one unused. */
export const CARRY_MS = 5000;

/**
 * The task page's arrival: whether New task's box carried its focus here, read once (the flag is cleared after
 * mounting) and used once (`used`, so a box mounted again on the same page takes no focus).
 */
export function useArrivedFocus(conversation: string): {
  arrived: boolean;
  used: () => void;
} {
  const cache = useQueryClient();
  const [arrived, setArrived] = useState(() => {
    const stamp = cache.getQueryData<number>(carriedFocusKey(conversation));
    return typeof stamp === "number" && Date.now() - stamp <= CARRY_MS;
  });
  useEffect(() => {
    cache.removeQueries({
      queryKey: carriedFocusKey(conversation),
      exact: true,
    });
  }, [cache, conversation]);
  const used = useCallback(() => setArrived(false), []);
  return { arrived, used };
}
