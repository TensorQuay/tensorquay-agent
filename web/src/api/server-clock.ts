/**
 * The reader's clock minus the server's, in ms, from the time every answer carries (WEB-U-732). The header has no part
 * of a second and an answer takes its time to come, so each difference is a little too large: the smallest is nearest.
 */
export function createServerClock() {
  let smallest: number | null = null;
  return {
    hear(headers: Headers, now: number): void {
      // The gateway lets nothing keep its answers; one that was kept carries the time it was made.
      if (!headers.get("cache-control")?.includes("no-store")) return;
      if (headers.has("age")) return;
      const difference = now - Date.parse(headers.get("date") ?? "");
      if (Number.isNaN(difference)) return;
      smallest = Math.min(difference, smallest ?? difference);
    },
    /** Null until an answer gave the time. */
    offset: (): number | null => smallest,
  };
}

/** This page's: the transport hears it, a task's live counts read it. */
export const serverClock = createServerClock();
