import { useEffect, useRef } from "react";

/**
 * How long the app's own ticks may stop before a previewed page counts as having frozen it (plan row 12, for 18.3). A
 * browser that runs a sandboxed frame on the app's thread (WebKit: Safari on the Mac, iPhone and iPad) stops the app
 * while the page's script runs; one that isolates the frame (desktop Chrome) never does, so nothing happens there.
 * Two seconds is well past a busy app's own longest work and well short of a page that hangs (8 s in WEB-E2E-122).
 */
export const FREEZE_MS = 2_000;
/** How often the app ticks while it watches. */
export const TICK_MS = 250;

/**
 * Calls `onFreeze(ms)` once the app's ticks stop for longer than {@link FREEZE_MS} while `watching`: judged by what
 * happened, in any browser, never by its name. A hidden tab is throttled by the browser, not frozen by the page, so a
 * gap that saw the tab hidden is not a freeze. The clock is `Date.now`, which test timers can move.
 */
export function useFreezeWatch(
  watching: boolean,
  onFreeze: (ms: number) => void,
) {
  // The latest callback, without restarting the watch when the caller's closure changes.
  const said = useRef(onFreeze);
  useEffect(() => {
    said.current = onFreeze;
  });
  useEffect(() => {
    if (!watching) return;
    let last = Date.now();
    // Back in view: the gap behind it was the browser's throttling of a hidden tab, so counting starts again.
    const visibility = () => {
      if (document.visibilityState === "visible") last = Date.now();
    };
    const tick = () => {
      const now = Date.now();
      const gap = now - last;
      last = now;
      if (document.visibilityState === "hidden") return;
      if (gap - TICK_MS > FREEZE_MS) said.current(gap);
    };
    const timer = window.setInterval(tick, TICK_MS);
    document.addEventListener("visibilitychange", visibility);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visibility);
    };
  }, [watching]);
}
