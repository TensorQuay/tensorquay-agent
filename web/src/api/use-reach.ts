import { onlineManager } from "@tanstack/react-query";
import { useSyncExternalStore } from "react";

import { onReach, reachNow, type Reach } from "./reach";

/** Whether the server answers, as the app knows it now. */
export function useReach(): Reach {
  return useSyncExternalStore(onReach, reachNow, () => "answers");
}

/**
 * Whether only a page load can help now: the server hasn't answered for a while, or the browser cut the page off
 * (WEB-U-629, WEB-U-728). Not while the browser itself is offline, when a reload would lose the page for nothing.
 */
export function useOutOfReach(): "lost" | "cutOff" | null {
  const reach = useReach();
  const online = useSyncExternalStore(
    (listener) => onlineManager.subscribe(listener),
    () => onlineManager.isOnline(),
    () => true,
  );
  return online && (reach === "lost" || reach === "cutOff") ? reach : null;
}

/** Whether requests only wait while a stream of the page goes on (WEB-U-962): a reload wouldn't help. */
export const useSlowReach = () => useReach() === "slow";
