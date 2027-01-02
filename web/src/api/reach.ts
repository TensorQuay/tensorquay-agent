/**
 * Whether the server answers (WEB-U-629). Any HTTP answer counts, a refusal and an error too; a request that ended on
 * the network or at its timeout got none. A page can't tell why: a server that is down, or a certificate the browser
 * stopped trusting, which it shows only when the page itself is loaded.
 *
 * It can tell two cases apart while a live stream of the page goes on bringing something, as then the server runs. Requests
 * that the network refuses all the same mean that the browser has cut the page off (`cutOff`, WEB-U-728). A certificate
 * renewed under an open page does that: the connections it has go on, and it gets no new one. Requests that only wait have
 * another reason (`slow`, WEB-U-962): the browser has no connection left for them, or the server is busy. Neither is a
 * server that is away, and a reload would help neither.
 *
 * A stream that is only open proves nothing: it stays so when the network path or the server's power is gone. So the
 * server sends a sign of life on it, an event named `alive`, every 15 s however quiet its task is.
 */
export type Reach = "answers" | "failing" | "lost" | "cutOff" | "slow";

/** How long without one answer until the server counts as lost: past a cut, and most restarts of the gateway. */
const LOST_AFTER_MS = 8_000;
/** As long, with a stream that goes on: no restart leaves one, so only a request cut by chance has to be past. */
const CUT_OFF_AFTER_MS = 2_500;
/** When the next sign of life is overdue. Until then an open stream's silence says nothing (WEB-U-968). */
const SIGN_DUE_MS = 20_000;
/** How long a stream's last word or sign of life proves that the server runs. */
const SILENT_AFTER_MS = 60_000;
/** `EventSource.OPEN` and `EventSource.CLOSED`, which a test's stand-in has no class for. */
const OPEN = 1;
const CLOSED = 2;

type Stream = {
  readonly readyState: number;
  addEventListener?: (type: string, listener: () => void) => void;
};
const streams = new Set<Stream>();
/** When a stream last brought something. */
let heard = 0;
const hear = () => {
  heard = Date.now();
};

/** Counts a live stream of the page's; one that closed for good goes by itself. */
export function live(stream: Stream) {
  for (const each of streams)
    if (each.readyState === CLOSED) streams.delete(each);
  streams.add(stream);
  for (const sign of ["open", "message", "alive"])
    stream.addEventListener?.(sign, hear);
}

const streamOpen = () =>
  [...streams].some((stream) => stream.readyState === OPEN);

/** Whether a stream brought something in the last `ms`. Below zero the computer's clock was set back: that says nothing. */
const heardWithin = (ms: number) => {
  const silent = Date.now() - heard;
  return silent >= 0 && silent < ms;
};

/** Whether a stream brought something since `from`, and not long ago: one that fell silent proves nothing any more. */
const goesOn = (from: number) => heard > from && heardWithin(SILENT_AFTER_MS);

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
  const runs = streamOpen() && goesOn(since);
  if (!silent && failing >= CUT_OFF_AFTER_MS && runs) become("cutOff");
  else if (failing < LOST_AFTER_MS) become("failing");
  else if (runs) become("slow");
  // The server may be well, and its next sign on the way: the page waits for that before it calls the server lost.
  else become(streamOpen() && heardWithin(SIGN_DUE_MS) ? "failing" : "lost");
}

export const reachNow = (): Reach => reach;

export function onReach(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}
