import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { conversationId, ready, transcriptFrames } from "../test/frames";

import { STREAM_OPEN_WAIT_MS } from "./store";
import { useTranscript } from "./use-transcript";

/** A browser event stream the test drives: open, error with a ready state, close. */
class FakeSource extends EventTarget {
  static opened: FakeSource[] = [];
  readyState = 0;
  closed = false;
  constructor(readonly url: string) {
    super();
    FakeSource.opened.push(this);
  }
  close() {
    this.closed = true;
    this.readyState = 2;
  }
}
afterEach(() => {
  FakeSource.opened = [];
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});
function mount(cache: QueryClient) {
  const wrapper = ({ children }: { children: ReactNode }) => (
    <QueryClientProvider client={cache}>{children}</QueryClientProvider>
  );
  return renderHook(() => useTranscript(conversationId), { wrapper });
}

// One mounted conversation owns one native stream (WEB-U-002): opened on mount, closed on unmount; a stream the
// browser gave up on makes the page check the session again.
describe("WEB-U-002 the conversation's event stream", () => {
  it("opens the conversation's stream on mount, goes live and closes it on unmount", async () => {
    vi.stubGlobal("EventSource", FakeSource);
    const { result, unmount } = mount(new QueryClient());
    const [source] = FakeSource.opened;
    expect(source?.url).toBe(
      `/api/v1/conversations/${conversationId}/events?stream=1&protocol=1`,
    );
    expect(result.current.connection).toBe("connecting");
    act(() => {
      source?.dispatchEvent(new Event("open"));
    });
    // Snapshots are published on the next animation frame.
    await waitFor(() => expect(result.current.connection).toBe("live"));
    unmount();
    expect(source?.closed).toBe(true);
  });

  it("checks the session again once the browser closes the stream for good, not while it reconnects", async () => {
    vi.stubGlobal("EventSource", FakeSource);
    const cache = new QueryClient();
    const invalidate = vi.spyOn(cache, "invalidateQueries");
    const { result } = mount(cache);
    const [source] = FakeSource.opened;
    act(() => {
      source?.dispatchEvent(new Event("error"));
    });
    // Snapshots are published on the next animation frame.
    await waitFor(() => expect(result.current.connection).toBe("reconnecting"));
    expect(invalidate).not.toHaveBeenCalled();
    if (source) source.readyState = 2;
    act(() => {
      source?.dispatchEvent(new Event("error"));
    });
    expect(invalidate).toHaveBeenCalledWith({ queryKey: ["session"] });
    // A task deleted meanwhile is said to be gone, not only its stream (WEB-U-622).
    expect(invalidate).toHaveBeenCalledWith({
      queryKey: ["conversation", conversationId],
    });
    // It goes on trying: the answer may have been a proxy's, for a gateway that restarts (WEB-U-622).
    expect(result.current.connection).toBe("reconnecting");
  });
});

// WEB-U-622: while a proxy answered for the gateway, other reads failed too, the sidebar's among them. They are asked for
// again as soon as the task's record can be read, and the stream is opened.
it("WEB-U-622 reads what had failed again once the gateway is back", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  try {
    vi.stubGlobal("EventSource", FakeSource);
    const record = vi
      .spyOn(api, "conversation")
      .mockResolvedValue({} as Conversation);
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    const list = vi
      .fn<() => Promise<string>>()
      .mockRejectedValueOnce(new Error("502"))
      .mockResolvedValue("tasks");
    const fine = vi.fn(() => Promise.resolve("models"));
    await cache.prefetchQuery({ queryKey: ["list"], queryFn: list });
    await cache.prefetchQuery({ queryKey: ["models"], queryFn: fine });
    const { unmount } = mount(cache);
    const [source] = FakeSource.opened;
    if (source) source.readyState = 2;
    act(() => {
      source?.dispatchEvent(new Event("error"));
    });
    expect(record).not.toHaveBeenCalled();
    await act(() => vi.advanceTimersByTimeAsync(STREAM_OPEN_WAIT_MS * 1.2));
    expect(record).toHaveBeenCalledOnce();
    expect(FakeSource.opened).toHaveLength(2);
    expect(cache.getQueryData(["list"])).toBe("tasks");
    expect(fine).toHaveBeenCalledOnce();
    unmount();
  } finally {
    vi.useRealTimers();
  }
});

// WEB-U-580: the task page's stream holds a first load's replay when the page has the task's record.
describe("WEB-U-580 the task page holds its first load's replay", () => {
  it("reads as loading until the replay's closing session frame, then shows the task", async () => {
    vi.stubGlobal("EventSource", FakeSource);
    const cache = new QueryClient();
    const wrapper = ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    );
    const { result, unmount } = renderHook(
      () =>
        useTranscript(conversationId, {
          run_status: "completed",
          last_activity_at: "2026-01-01T00:00:10Z",
        }),
      { wrapper },
    );
    const [source] = FakeSource.opened;
    const send = (value: unknown) =>
      source?.dispatchEvent(
        new MessageEvent("message", { data: JSON.stringify(value) }),
      );
    act(() => {
      if (source) source.readyState = 1;
      source?.dispatchEvent(new Event("open"));
      for (const value of transcriptFrames) send(value);
    });
    await new Promise((resolve) => setTimeout(resolve, 50));
    expect(result.current.connection).toBe("connecting");
    expect(result.current.transcript.lastSeq).toBe(0);
    act(() => {
      send({ ...ready, resumed: true });
    });
    await waitFor(() => expect(result.current.connection).toBe("live"));
    expect(result.current.transcript.lastSeq).toBeGreaterThan(0);
    unmount();
  });
});
