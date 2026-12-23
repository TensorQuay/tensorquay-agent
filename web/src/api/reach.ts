/**
 * Whether the server answers (WEB-U-629). Any HTTP answer counts, a refusal and an error too; a request that ended on
 * the network or at its timeout got none. A page can't tell why: a server that is down, or a certificate the browser
 * stopped trusting, which it shows only when the page itself is loaded.
 *
 * It can tell one case apart (WEB-U-728): while a live stream of the page is open, the server runs, and requests that the
 * network refuses all the same mean that the browser has cut the page off (`cutOff`). A certificate renewed under an open
 * page does that: the connections it has go on, and it gets no new one.
 */
export type Reach = "answers" | "failing" | "lost" | "cutOff";

/** How long without one answer until the server counts as lost: past a cut, and most restarts of the gateway. */
const LOST_AFTER_MS = 8_000;
/** As long, with a stream open: no restart leaves one, so only a request cut by chance has to be past. */
const CUT_OFF_AFTER_MS = 2_500;
/** `EventSource.OPEN` and `EventSource.CLOSED`, which a test's stand-in has no class for. */
const OPEN = 1;
const CLOSED = 2;

type Stream = Pick<EventSource, "readyState">;
const streams = new Set<Stream>();

/** Counts a live stream of the page's; one that closed for good goes by itself. */
export function live(stream: Stream) {
  for (const each of streams)
    if (each.readyState === CLOSED) streams.delete(each);
  streams.add(stream);
}

const streamOpen = () =>
  [...streams].some((stream) => stream.readyState === OPEN);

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

/** A request that got no answer; `silent` when it ran into its timeout, which says nothing of the browser. */
export function unanswered(silent = false) {
  since ??= Date.now();
  const failing = Date.now() - since;
  if (!silent && failing >= CUT_OFF_AFTER_MS && streamOpen()) become("cutOff");
  else become(failing < LOST_AFTER_MS ? "failing" : "lost");
}

export const reachNow = (): Reach => reach;

export function onReach(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
