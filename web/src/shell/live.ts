import { useEffect, useSyncExternalStore } from "react";

import { AWAITS_LIVE, NOT_LIVE_ID } from "./live-marks";

export { AWAITS_LIVE, NOT_LIVE_ID };

// The page's readiness for useSyncExternalStore: false in the server's HTML and while hydrating, true once live.
const noChange = () => () => {};
const isLive = () => true;
const notLive = () => false;

/**
 * Whether the page is live (hydrated), and the mark for a control that waits for it. The only place that tells the two
 * apart: a control disabled until then spreads `mark`, so the layout's script can say when the page never went live
 * (WEB-U-643). A note it already showed goes away once no control waits any more (a slow line, not a missing file).
 */
export function usePageLive(): {
  ready: boolean;
  mark: { [AWAITS_LIVE]?: "" };
} {
  const ready = useSyncExternalStore(noChange, isLive, notLive);
  useEffect(() => {
    if (!ready || document.querySelector(`[${AWAITS_LIVE}]`)) return;
    const note = document.getElementById(NOT_LIVE_ID);
    if (note) note.hidden = true;
  }, [ready]);
  return { ready, mark: ready ? {} : { [AWAITS_LIVE]: "" } };
}
