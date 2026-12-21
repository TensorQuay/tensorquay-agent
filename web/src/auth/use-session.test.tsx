import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { fakeGateway, me, problem } from "../test/workspaces";

import { useSession } from "./use-session";

// WEB-U-677: a session check that failed after an earlier answer (the server away a moment) is asked again by itself,
// so a page nobody touches no longer says "The server had a problem" once the server is back (seen 19 Dec 2026 on a
// real installation: New task, Channels and a settings form still said it 150 s later). A refusal is not asked again.
let answer: () => Response;
let gateway: ReturnType<typeof fakeGateway>;

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  answer = () => Response.json(me);
  gateway = fakeGateway({ "GET /api/v1/auth/me": () => answer() });
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) =>
    gateway.fetch(input, init),
  );
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

function session() {
  const cache = new QueryClient();
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  return renderHook(() => useSession(), { wrapper });
}
const asked = () =>
  gateway.calls.filter((call) => call.method === "GET").length;

describe("WEB-U-677 a failed session check after an earlier answer", () => {
  it("is asked again by itself until the server answers", async () => {
    const { result } = session();
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    answer = () => problem(502, "bad_gateway");
    await act(() => result.current.refetch());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    expect(result.current.data).toEqual(me);
    const before = asked();
    await act(() => vi.advanceTimersByTimeAsync(6_000));
    expect(asked()).toBeGreaterThan(before);
    answer = () => Response.json(me);
    await act(() => vi.advanceTimersByTimeAsync(6_000));
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    expect(result.current.error).toBeNull();
  });

  it("is not asked again after a refusal", async () => {
    const { result } = session();
    await vi.waitFor(() => expect(result.current.isSuccess).toBe(true));
    answer = () => problem(401, "unauthorized");
    await act(() => result.current.refetch());
    await vi.waitFor(() => expect(result.current.isError).toBe(true));
    const before = asked();
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(asked()).toBe(before);
  });
});
