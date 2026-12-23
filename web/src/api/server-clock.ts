/** How many arrivals a difference between two clocks is taken from: enough that one came quickly, few enough to forget. */
const ARRIVALS = 20;

/** `recent` with one more arrival's difference: only the latest count, so a clock set right meanwhile is followed. */
export const withArrival = (recent: readonly number[], difference: number) =>
  [...recent, difference].slice(-ARRIVALS);

/**
 * The reader's clock minus the server's, in ms, from the time every answer carries (WEB-U-732). The header has no part
 * of a second and an answer takes its time to come, so each difference is a little too large: the smallest of the latest
 * is nearest (WEB-U-734).
 */
export function createServerClock() {
  let recent: readonly number[] = [];
  return {
    hear(headers: Headers, now: number): void {
      // The gateway lets nothing keep its answers; one that was kept carries the time it was made.
      if (!headers.get("cache-control")?.includes("no-store")) return;
      if (headers.has("age")) return;
      const difference = now - Date.parse(headers.get("date") ?? "");
      if (Number.isNaN(difference)) return;
      recent = withArrival(recent, difference);
    },
    /** Null until an answer gave the time. */
    offset: (): number | null => (recent.length ? Math.min(...recent) : null),
  };
}

/** This page's: the transport hears it, a task's live counts read it. */
export const serverClock = createServerClock();
