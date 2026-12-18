/**
 * Whether the server answers (WEB-U-629). Any HTTP answer counts, a refusal and an error too; a request that ended on
 * the network or at its timeout got none. A page can't tell why: a server that is down, or a certificate the browser
 * stopped trusting, which it shows only when the page itself is loaded.
 */
export type Reach = "answers" | "failing" | "lost";

/** How long without one answer until the server counts as lost: past a cut, and most restarts of the gateway. */
const LOST_AFTER_MS = 8_000;

let since: number | null = null;
let reach: Reach = "answers";
const listeners = new Set<() => void>();

function become(next: Reach) {
  if (next === reach) return;
  reach = next;
  for (const listener of listeners) listener();
}

export function answered() {
  since = null;
  become("answers");
}

export function unanswered() {
  since ??= Date.now();
  become(Date.now() - since < LOST_AFTER_MS ? "failing" : "lost");
}

export const reachNow = (): Reach => reach;

export function onReach(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
