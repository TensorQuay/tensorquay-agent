import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import type { QueuedMessage } from "../protocol/generated/api";

import { emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useHeldMessages } from "./use-held";

const id = "0195d8c0-0000-7000-8000-000000000001";
const at = (now: Partial<Transcript> = {}): Transcript => ({
  ...emptyTranscript(),
  ...now,
});
const message = (
  key: string,
  state: QueuedMessage["state"],
): QueuedMessage => ({
  id: key,
  text: `Message ${key}`,
  attachments: [],
  author: { id: "u-me", email: "me@example.invalid" },
  created_at: "2026-09-29T06:00:00Z",
  state,
});

/** One query client per test, kept across renders. */
function provider() {
  const client = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  return function Wrapper({ children }: { children: ReactNode }) {
    return (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    );
  };
}

afterEach(() => vi.restoreAllMocks());

// GW-I-129: the composer's list is the gateway's, read again whenever the stream says it changed.
describe("WEB-U-079 the task's held messages", () => {
  it("lists held and dropped messages, not sent ones, and reads them again on a message.queue frame", async () => {
    const list = vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [
        message("1", "held"),
        message("2", "dropped"),
        message("3", "sent"),
      ],
    });
    const { result, rerender } = renderHook(
      ({ version }) => useHeldMessages(id, at({ heldVersion: version }), true),
      { wrapper: provider(), initialProps: { version: 0 } },
    );
    await waitFor(() => expect(result.current.held).toHaveLength(1));
    expect(result.current.dropped.map((value) => value.id)).toEqual(["2"]);
    rerender({ version: 1 });
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  });

  // WEB-U-820: a message keeps its place while the list is ahead of the page, in its own task only.
  it("never shows a task the message that stood in the one before", async () => {
    const other = "0195d8c0-0000-7000-8000-000000000002";
    const handed = { ...message("1", "sent"), taken: false as const };
    vi.spyOn(api, "queuedMessages").mockImplementation((task) =>
      Promise.resolve(
        task === id ? { items: [handed], seq: 3 } : { items: [], seq: 9 },
      ),
    );
    const { result, rerender } = renderHook(
      ({ task }) => useHeldMessages(task, at({ lastSeq: 3 }), true),
      { wrapper: provider(), initialProps: { task: other } },
    );
    await waitFor(() => expect(result.current.listed).toEqual([]));
    rerender({ task: id });
    await waitFor(() => expect(result.current.waiting).toHaveLength(1));
    // Back to the one before, whose list the page still has.
    rerender({ task: other });
    expect(result.current.listed).toEqual([]);
    expect(result.current.waiting).toEqual([]);
  });

  // GW-I-129: message.queue frames are never replayed, so a tab whose stream dropped reads again once it is back.
  it("reads the held messages again when the stream reconnects", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [] });
    const { rerender } = renderHook(
      ({ live }) => useHeldMessages(id, at(), live),
      { wrapper: provider(), initialProps: { live: true } },
    );
    await waitFor(() => expect(list).toHaveBeenCalledOnce());
    rerender({ live: false });
    expect(list).toHaveBeenCalledOnce();
    rerender({ live: true });
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
  });

  it.each([
    [new ApiError(409, "message_sent", "Sent"), "composer.alreadySent"],
    [new ApiError(404, "not_found", "Gone"), null],
    [new ApiError(503, "unavailable", "Down"), "composer.heldFailed"],
  ])("says what a Cancel that failed with %s means", async (error, notice) => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [] });
    vi.spyOn(api, "cancelQueuedMessage").mockRejectedValue(error);
    const { result } = renderHook(() => useHeldMessages(id, at(), true), {
      wrapper: provider(),
    });
    await act(() => result.current.remove("1"));
    expect(result.current.notice).toBe(notice);
  });

  // WEB-U-647 (design note waiting-messages): an edit is sent only once its waiting message is removed, so the page
  // needs to know what the gateway answered: removed (or already gone), sent, or a failure.
  it.each([
    [null, "removed"],
    [new ApiError(404, "not_found", "Gone"), "removed"],
    [new ApiError(409, "message_sent", "Sent"), "sent"],
    [new ApiError(503, "unavailable", "Down"), "failed"],
    [new Error("offline"), "failed"],
  ])(
    "answers what a remove did when the gateway answered %s",
    async (error, outcome) => {
      vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [] });
      const cancel = vi.spyOn(api, "cancelQueuedMessage");
      if (error) cancel.mockRejectedValue(error);
      else cancel.mockResolvedValue(undefined);
      const { result } = renderHook(() => useHeldMessages(id, at(), true), {
        wrapper: provider(),
      });
      let answered: unknown;
      await act(async () => {
        answered = await result.current.remove("1");
      });
      expect(answered).toBe(outcome);
    },
  );
});

// A screen review before 17.0 (GW-I-173): a message waiting for a free slot, or for its sandbox to start, is listed so
// every viewer can cancel it; one that had already started says so in its own words.
describe("WEB-U-167 a message waiting for a slot", () => {
  it("lists waiting messages apart from held ones", async () => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [message("1", "waiting_for_slot"), message("2", "held")],
    });
    const { result } = renderHook(
      () => useHeldMessages(id, at({ sandbox: "queued" }), true),
      {
        wrapper: provider(),
      },
    );
    await waitFor(() =>
      expect(result.current.waiting.map((value) => value.id)).toEqual(["1"]),
    );
    expect(result.current.held.map((value) => value.id)).toEqual(["2"]);
  });

  // WEB-U-571: a watcher's turn waiting for a slot is no bubble of the person's; held, it stays in the list as its own.
  it("keeps a turn no person typed out of the person's waiting bubbles", async () => {
    const watcher = { kind: "watcher" as const, watcher: "w1" };
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [
        { ...message("1", "waiting_for_slot"), origin: watcher },
        message("2", "waiting_for_slot"),
        { ...message("3", "held"), origin: watcher },
      ],
    });
    const { result } = renderHook(
      () => useHeldMessages(id, at({ sandbox: "queued" }), true),
      {
        wrapper: provider(),
      },
    );
    await waitFor(() =>
      expect(result.current.waiting.map((value) => value.id)).toEqual(["2"]),
    );
    expect(result.current.held.map((value) => value.id)).toEqual(["3"]);
  });

  // A task that queues again (a message to a sandbox that had gone) sends no message.queue: the list is read then.
  it("reads the list again when the task starts waiting", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [] });
    const { rerender } = renderHook(
      ({ waiting }) =>
        useHeldMessages(
          id,
          at({ sandbox: waiting ? "queued" : "ready" }),
          true,
        ),
      { wrapper: provider(), initialProps: { waiting: false } },
    );
    await waitFor(() => expect(list).toHaveBeenCalledOnce());
    rerender({ waiting: true });
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    rerender({ waiting: true });
    expect(list).toHaveBeenCalledTimes(2);
  });

  // TEST: WEB-U-868
  it("has a cancelled one gone at once, also while the page is behind the list, and in its own task only", async () => {
    const other = "0195d8c0-0000-7000-8000-000000000002";
    // The gateway's list is slow to say so: it is still the one from before the cancel.
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [message("1", "waiting_for_slot")],
      seq: 9,
    });
    vi.spyOn(api, "cancelQueuedMessage").mockResolvedValue(undefined);
    const waits = at({ sandbox: "queued", lastSeq: 3 });
    const { result, rerender } = renderHook(
      ({ task }) => useHeldMessages(task, waits, true),
      { wrapper: provider(), initialProps: { task: id } },
    );
    await waitFor(() => expect(result.current.waiting).toHaveLength(1));
    await act(() => result.current.remove("1"));
    await waitFor(() => expect(result.current.waiting).toEqual([]));
    expect(result.current.listed).toEqual([]);
    expect(result.current.held).toEqual([]);
    // Another task counts its messages anew.
    rerender({ task: other });
    await waitFor(() => expect(result.current.waiting).toHaveLength(1));
  });

  it("says a waiting message that had already started did, and a held one that it was sent", async () => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [message("1", "waiting_for_slot"), message("2", "held")],
    });
    vi.spyOn(api, "cancelQueuedMessage").mockRejectedValue(
      new ApiError(409, "message_sent", "Sent"),
    );
    const { result } = renderHook(
      () => useHeldMessages(id, at({ sandbox: "queued" }), true),
      {
        wrapper: provider(),
      },
    );
    await waitFor(() => expect(result.current.waiting).toHaveLength(1));
    await act(() => result.current.remove("1"));
    expect(result.current.notice).toBe("composer.alreadyStarted");
    await act(() => result.current.remove("2"));
    expect(result.current.notice).toBe("composer.alreadySent");
  });
});
