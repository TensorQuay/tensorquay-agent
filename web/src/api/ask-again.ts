import type { Query, QueryClient } from "@tanstack/react-query";

import { ApiError } from "./error";
import { onReach, reachNow } from "./reach";

/** The longest pause before a list that is cut every time, while the server answers others, is asked for again. */
const MAX_WAIT_MS = 60_000;
/** The same for one answered for a server that is away: its return isn't told, only another try finds it (WEB-U-743). */
const AWAY_WAIT_MS = 10_000;

/** The same for a task's changes: each reading asks its environment for every file, however it ends (WEB-U-825). */
const CHANGES_WAIT_MS = 240_000;
/** The longest pause before a query that ends in `usual` at most is asked for again. */
const longest = (query: Query, usual: number) =>
  ofChanges(query) ? CHANGES_WAIT_MS : usual;
/** Whether a query reads a run's changes: its key is "changes", the task and the run. */
const ofChanges = ({ queryKey }: Query) => queryKey[0] === "changes";
/**
 * What waits together: the changes of one task's runs, as one environment is asked for them all, else each query alone.
 */
const together = (query: Query) =>
  ofChanges(query)
    ? JSON.stringify(query.queryKey.slice(0, 2))
    : query.queryHash;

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
 *
 * The changes of a task's runs wait as one, up to 4 minutes: a page with ten finished answers asked ten times as often as
 * one with a single answer (WEB-U-825). One of them is asked for all, each in its turn; once one that wasn't there has
 * come, by this, Try again or a new run's end, the others are asked at once.
 */
export function askAgain(client: QueryClient) {
  const cache = client.getQueryCache();
  const asked = new Map<string, number>();
  const waits = new Map<string, ReturnType<typeof setTimeout>>();
  const came = new Set(
    cache
      .getAll()
      .filter(({ state }) => state.status === "success")
      .map(({ queryHash }) => queryHash),
  );
  const again = (query: Query) =>
    void client.refetchQueries({
      queryKey: query.queryKey,
      exact: true,
      type: "active",
    });
  /** The queries on the page that wait with this one. */
  const group = (key: string) =>
    cache
      .getAll()
      .filter(
        (query) =>
          together(query) === key && waiting(query) && query.isActive(),
      );
  /** Whether one of them is being read now: nothing is asked beside it, and its end looks at the others (WEB-U-875). */
  const reading = (key: string) =>
    cache
      .getAll()
      .some(
        (query) =>
          together(query) === key && query.state.fetchStatus === "fetching",
      );
  const look = (query: Query) => {
    const key = together(query);
    if (reachNow() !== "answers" || !waiting(query) || waits.has(key)) return;
    const times = asked.get(key) ?? 0;
    waits.set(
      key,
      setTimeout(
        () => {
          waits.delete(key);
          // Another reader may have it by now, or the server may be gone again: its next answer looks once more.
          const left = group(key);
          const next = left[times % left.length];
          if (reachNow() !== "answers" || !next || reading(key)) return;
          asked.set(key, times + 1);
          again(next);
        },
        away(query)
          ? Math.min(1000 * 2 ** times, longest(query, AWAY_WAIT_MS))
          : times && Math.min(500 * 2 ** times, longest(query, MAX_WAIT_MS)),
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
      const key = together(query);
      // However its reading ended, another that waits with it has its turn: refused for good, it may have been the one
      // asked for them all (WEB-U-867).
      const turn = () => {
        const [other] = key === query.queryHash ? [] : group(key);
        if (other) look(other);
      };
      if (type === "removed") {
        came.delete(query.queryHash);
        if (key === query.queryHash) asked.delete(key);
      } else if (query.state.status === "success") {
        // Read again, as at each change of a run, it says nothing new of the others.
        if (came.has(query.queryHash)) {
          turn();
          return;
        }
        came.add(query.queryHash);
        asked.delete(key);
        if (key !== query.queryHash)
          for (const other of group(key)) again(other);
      }
      // The server may have answered another request before this one's end was known.
      else if (type === "updated") {
        if (query.state.status === "error") came.delete(query.queryHash);
        look(query);
        turn();
      }
    },
  );
  return () => {
    stopReach();
    stopCache();
    for (const wait of waits.values()) clearTimeout(wait);
  };
}
