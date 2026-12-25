import type { Query, QueryClient } from "@tanstack/react-query";

import { ApiError } from "./error";
import { onReach, reachNow } from "./reach";

/** The longest pause before a list that is cut every time, while the server answers others, is asked for again. */
const MAX_WAIT_MS = 60_000;
/** The same for one answered for a server that is away: its return isn't told, only another try finds it (WEB-U-743). */
const AWAY_WAIT_MS = 10_000;

/** Whether a query ended without any HTTP answer: a refusal or a server's error is an answer, and stays as it is. */
const cut = ({ state: { status, fetchStatus, error } }: Query) =>
  status === "error" &&
  fetchStatus === "idle" &&
  error instanceof ApiError &&
  (error.code === "network" || error.code === "timeout");

/** Whether a query was answered for a server that is away: by the proxy before it, or by it without its database. */
const away = ({ state: { status, error } }: Query) =>
  status === "error" &&
  error instanceof ApiError &&
  error.status >= 502 &&
  error.status <= 504;

/** Whether a query waits to be asked again: a refusal, and an error of the server's own, stay as they are. */
const waiting = (query: Query) =>
  cut(query) || (away(query) && query.state.fetchStatus === "idle");

/**
 * Reads again what a cut left unread, for the whole app (WEB-U-711): once the server answers, every query on the page
 * that ended without an answer is asked for once more. Asked at once the first time; one that is cut again and again
 * while the server answers others waits 1, 2, 4 s and so on, up to a minute, until it has its answer. One answered for a
 * server that is away waits so from the first time on, up to 10 s (WEB-U-743). Started at the first return or the first
 * such answer, so it looks at once at what is there.
 */
export function askAgain(client: QueryClient) {
  const cache = client.getQueryCache();
  const asked = new Map<string, number>();
  const waits = new Map<string, ReturnType<typeof setTimeout>>();
  const look = (query: Query) => {
    const key = query.queryHash;
    if (reachNow() !== "answers" || !waiting(query) || waits.has(key)) return;
    const times = asked.get(key) ?? 0;
    waits.set(
      key,
      setTimeout(
        () => {
          waits.delete(key);
          // Another reader may have it by now, or the server may be gone again: its next answer looks once more.
          if (reachNow() !== "answers" || !waiting(query)) return;
          asked.set(key, times + 1);
          void client.refetchQueries({
            queryKey: query.queryKey,
            exact: true,
            type: "active",
          });
        },
        away(query)
          ? Math.min(1000 * 2 ** times, AWAY_WAIT_MS)
          : times && Math.min(500 * 2 ** times, MAX_WAIT_MS),
      ),
    );
  };
  const all = () => {
    for (const query of cache.getAll()) look(query);
  };
  all();
  const stopReach = onReach(all);
  const stopCache = cache.subscribe(
    ({ query, type }: { query: Query; type: string }) => {
      if (type === "removed" || query.state.status === "success")
        asked.delete(query.queryHash);
      // The server may have answered another request before this one's end was known.
      else if (type === "updated") look(query);
    },
  );
  return () => {
    stopReach();
    stopCache();
    for (const wait of waits.values()) clearTimeout(wait);
  };
}
