/** How long a page may be out of sight before it lets go of its connection: longer than a short look elsewhere. */
export const REST_AFTER_MS = 10_000;

/**
 * Over plain HTTP a browser keeps six connections to one address, for all its windows together, and an open stream holds
 * one for good: from the sixth window on, no page got another answer (the Product Owner's screen of 1 Jan 2027). Over HTTPS
 * they share one.
 */
export const fewConnections = () => window.location.protocol === "http:";

/** Calls `rest` once the page has been out of sight for a while, and `wake` when it is looked at again (WEB-U-960). */
export function whileInSight(rest: () => void, wake: () => void): () => void {
  if (!fewConnections()) return () => undefined;
  let waiting: number | undefined;
  let resting = false;
  const look = () => {
    window.clearTimeout(waiting);
    if (document.visibilityState === "hidden") {
      if (resting) return;
      waiting = window.setTimeout(() => {
        resting = true;
        rest();
      }, REST_AFTER_MS);
    } else if (resting) {
      resting = false;
      wake();
    }
  };
  document.addEventListener("visibilitychange", look);
  look();
  return () => {
    window.clearTimeout(waiting);
    document.removeEventListener("visibilitychange", look);
  };
}
