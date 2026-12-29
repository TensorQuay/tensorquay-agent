import {
  QueryClient,
  QueryClientProvider,
  useQuery,
} from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { LIMITS } from "../test/user";

import { Unreachable } from "./Unreachable";

const me = {
  id: "0195d8c0-0000-7000-8000-000000000001",
  email: "admin@example.invalid",
  role: "admin",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};

/** What each list's address does: an HTTP status, or its requests, or only the next one, cut before any answer. */
const does = new Map<string, number | "cut" | "cut once">();
/** Every list request sent, by its address. */
let sent: string[] = [];
const fetched = vi.fn((input: string, init?: RequestInit) => {
  const path = new URL(input, "http://front.invalid").pathname;
  if (init?.signal?.aborted)
    return Promise.reject(new DOMException("aborted", "AbortError"));
  const now = does.get(path);
  if (path.startsWith("/list/")) sent.push(path);
  if (now === "cut once") does.delete(path);
  if (now === "cut" || now === "cut once" || does.get("*") === "cut")
    return Promise.reject(new TypeError("Failed to fetch"));
  if (now !== undefined && now !== 200)
    return Promise.resolve(
      Response.json(
        { error: { code: "internal", message: "x" } },
        { status: now },
      ),
    );
  return Promise.resolve(
    Response.json(path.startsWith("/list/") ? ["row"] : me),
  );
});

/** A list as the pages read theirs: one request, no retry of its own, and what it shows. */
function List({ name }: { name: string }) {
  const list = useQuery({
    // A run's changes are known by their key's first word.
    queryKey: [name === "changes" ? "changes" : "test-list", name],
    queryFn: ({ signal }) =>
      api.request(
        { name: "list", method: "GET", path: `/list/${name}` },
        (value) => value as string[],
        { signal },
      ),
    retry: false,
    staleTime: 60_000,
  });
  return (
    <p data-testid={name}>
      {list.isError ? "error" : list.data ? "rows" : "loading"}
    </p>
  );
}
function open(...names: string[]) {
  const client = new QueryClient();
  const page = (shown: string[]) => (
    <QueryClientProvider client={client}>
      <Unreachable />
      {shown.map((name) => (
        <List key={name} name={name} />
      ))}
    </QueryClientProvider>
  );
  const { rerender } = render(page(names));
  return (...shown: string[]) => rerender(page(shown));
}
/** The clock is a test's own, but what asks again is loaded in real time: it is waited for before the clock goes on. */
const passes = (ms: number) =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(0);
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(ms);
  });
const shows = (name: string) => screen.getByTestId(name).textContent;
const asked = (name: string) =>
  sent.filter((path) => path === `/list/${name}`).length;

beforeEach(() => {
  vi.useFakeTimers();
  vi.stubGlobal("fetch", fetched);
});
afterEach(async () => {
  does.clear();
  await act(() => api.me().then(() => undefined));
  cleanup();
  await vi.advanceTimersByTimeAsync(1000);
  sent = [];
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

// WEB-U-711: one request of an open page was cut (net::ERR_NETWORK_CHANGED, as when a laptop changes its Wi-Fi), and its
// list stayed on "The server could not be reached" for good, though the server answered everything after it.
it("WEB-U-711 a list whose one request was cut is read again once the server answers", async () => {
  does.set("/list/a", "cut once");
  open("a", "b");
  await passes(3_000);
  expect([shows("a"), shows("b")]).toEqual(["rows", "rows"]);
  expect([asked("a"), asked("b")]).toEqual([2, 1]);
});

it("WEB-U-711 every list a longer outage cut is read again, once each", async () => {
  does.set("*", "cut");
  open("a", "b", "c");
  await passes(60_000);
  expect([asked("a"), asked("b"), asked("c")]).toEqual([1, 1, 1]);
  does.clear();
  await passes(10_000);
  expect([shows("a"), shows("b"), shows("c")]).toEqual([
    "rows",
    "rows",
    "rows",
  ]);
  await passes(120_000);
  expect([asked("a"), asked("b"), asked("c")]).toEqual([2, 2, 2]);
});

it("WEB-U-711 a refusal and a server's error stay as they are", async () => {
  does.set("/list/refused", 403);
  does.set("/list/broken", 500);
  does.set("/list/cut", "cut once");
  open("refused", "broken", "cut");
  await passes(120_000);
  expect([shows("refused"), shows("broken"), shows("cut")]).toEqual([
    "error",
    "error",
    "rows",
  ]);
  expect([asked("refused"), asked("broken")]).toEqual([1, 1]);
});

it("WEB-U-711 a list that is cut every time while the server answers is asked ever more slowly", async () => {
  does.set("/list/a", "cut");
  open("a");
  await passes(10_000);
  const early = asked("a");
  expect(early).toBeGreaterThanOrEqual(2);
  expect(early).toBeLessThanOrEqual(6);
  await passes(10 * 60_000);
  // At most one a minute by then.
  expect(asked("a") - early).toBeLessThanOrEqual(14);
  does.delete("/list/a");
  await passes(60_000);
  expect(shows("a")).toBe("rows");
});

it("WEB-U-711 a list nobody looks at any more is not asked for", async () => {
  does.set("*", "cut");
  const show = open("a", "b");
  await passes(1_000);
  show("b");
  does.clear();
  await passes(60_000);
  expect([asked("a"), asked("b")]).toEqual([1, 2]);
});

// WEB-U-743 (18.6.1): behind a proxy, or with its database away, a server that is gone still answers: 502, 503 or 504.
// Channels and Settings › Models stayed on "could not be loaded" after it was back, until Try again was pressed.
it("WEB-U-743 a list answered with 502, 503 or 504 comes by itself once the server is back", async () => {
  does.set("/list/a", 502);
  does.set("/list/b", 503);
  does.set("/list/c", 504);
  open("a", "b", "c");
  await passes(60_000);
  expect([shows("a"), shows("b"), shows("c")]).toEqual([
    "error",
    "error",
    "error",
  ]);
  // Asked now and then, never in a rush: 1, 2, 4, 8 s apart, then every 10 s.
  expect(asked("a")).toBeGreaterThanOrEqual(5);
  expect(asked("a")).toBeLessThanOrEqual(10);
  does.clear();
  await passes(10_000);
  expect([shows("a"), shows("b"), shows("c")]).toEqual([
    "rows",
    "rows",
    "rows",
  ]);
  const then = sent.length;
  await passes(120_000);
  expect(sent.length).toBe(then);
});

it("WEB-U-743 a refusal and a server's error are never asked again by themselves", async () => {
  does.set("/list/refused", 403);
  does.set("/list/gone", 404);
  does.set("/list/broken", 500);
  does.set("/list/away", 502);
  open("refused", "gone", "broken", "away");
  await passes(60_000);
  expect([asked("refused"), asked("gone"), asked("broken")]).toEqual([1, 1, 1]);
});

it("WEB-U-825 a run's changes that can't be read are asked for ever more rarely, up to 4 minutes apart", async () => {
  does.set("/list/changes", 502);
  open("changes");
  // At 0, 1, 3, 7, 15, 31, 63, 127, 255 s, then every 240 s; every 10 s would be 360 times.
  await passes(3_600_000);
  expect(asked("changes")).toBeGreaterThanOrEqual(20);
  expect(asked("changes")).toBeLessThanOrEqual(24);
  const before = asked("changes");
  await passes(230_000);
  expect(asked("changes") - before).toBeLessThanOrEqual(1);
  // Cut each time instead, it is no quicker.
  does.set("/list/changes", "cut");
  const cuts = asked("changes");
  await passes(3_600_000);
  expect(asked("changes") - cuts).toBeLessThanOrEqual(17);
  does.clear();
  await passes(240_000);
  expect(shows("changes")).toBe("rows");
});
