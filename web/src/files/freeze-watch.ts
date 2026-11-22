import { useEffect, useRef } from "react";

/**
 * How long the app's own ticks may stop before a previewed page counts as having frozen it (plan row 12; about a
 * second, decided on 22 Nov 2026). A browser that runs a sandboxed frame on the app's thread (WebKit: Safari on the
 * Mac, iPhone and iPad) stops the app while the page's script runs; one that isolates the frame (desktop Chrome) never
 * does, so nothing happens there. A second is what a person notices as the app stopping, and well short of a page that
 * hangs (8 s in WEB-E2E-122).
 */
export const FREEZE_MS = 1_000;

/**
 * The pages that held the app this session, by task, path and version, with how long (whole seconds). Such a page
 * opens again with its scripts off and the reason, so only its first run can stop the app; running its scripts again
 * forgets it, and a new version of the file is a new page.
 */
const held = new Map<string, number>();
const heldKey = (task: string, path: string, version: string) =>
  `${task}\n${path}\n${version}`;
export const heldPages = {
  get: (task: string, path: string, version: string) =>
    held.get(heldKey(task, path, version)) ?? null,
  set: (task: string, path: string, version: string, seconds: number) =>
    held.set(heldKey(task, path, version), seconds),
  /** For tests: every page forgotten. */
  clear: () => held.clear(),
  forget: (task: string, path: string, version: string) =>
    held.delete(heldKey(task, path, version)),
};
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
