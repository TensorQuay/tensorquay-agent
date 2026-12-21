import { act, renderHook } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { conversationId } from "../test/frames";

import { emptyTranscript } from "./reducer";
import { useActions } from "./use-actions";

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function answer(held: boolean) {
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(() =>
      Promise.resolve(
        Response.json(
          {
            accepted: true,
            conversation_id: conversationId,
            message_id: "7",
            held,
          },
          { status: 202 },
        ),
      ),
    ),
  );
}

// WEB-U-367 (a live check before 17.0): a message sent while the person had control of the desktop read
// "Sending…" in the header and under its bubble, while the composer said "Sends when you hand back the desktop". 16e's
// gateway didn't answer it held; dev's does (GW-I-219). Held, for a run or for Take over, it is the composer's line
// alone: nothing on the page says it is sending.
describe("WEB-U-367 a held message reads as held, never as sending", () => {
  it("leaves no pending bubble and no Sending once the gateway answers it held", async () => {
    answer(true);
    const transcript = { ...emptyTranscript(), sandbox: "ready" as const };
    const { result } = renderHook(() => useActions(conversationId, transcript));
    await act(() => result.current.send("Sign in done, carry on"));
    expect(result.current.prompt).toBeNull();
    expect(result.current.sending).toBe(false);
  });

  it("keeps a message that isn't held as sending until the stream has it", async () => {
    answer(false);
    const transcript = { ...emptyTranscript(), sandbox: "ready" as const };
    const { result } = renderHook(() => useActions(conversationId, transcript));
    await act(() => result.current.send("Go on"));
    expect(result.current.prompt).toMatchObject({
      text: "Go on",
      status: "sending",
    });
    expect(result.current.sending).toBe(true);
  });
});

// WEB-U-563 (GW-I-406): Send now asks the gateway to stop the running run and keep what waits behind it; a retry of the
// same press reuses its key, and with no run going nothing is asked.
describe("WEB-U-563 Send now asks once, for the running run", () => {
  it("posts the run's send-now with one key across a retry, and nothing with no run going", async () => {
    const fetch = vi.fn<typeof globalThis.fetch>(() =>
      Promise.resolve(
        Response.json(
          { accepted: true, conversation_id: conversationId },
          { status: 202 },
        ),
      ),
    );
    vi.stubGlobal("fetch", fetch);
    const running = {
      ...emptyTranscript(),
      sandbox: "ready" as const,
      run: { id: "run-1", status: "running" as const },
    };
    const { result } = renderHook(() => useActions(conversationId, running));
    // It answers the run it asked to stop, so the page can say whether that run was really stopped (WEB-U-648).
    let asked: unknown;
    await act(async () => {
      asked = await result.current.sendNow();
    });
    expect(asked).toBe("run-1");
    await act(() => result.current.sendNow());
    expect(fetch).toHaveBeenCalledTimes(2);
    const keys = fetch.mock.calls.map(([input, init]) => {
      const url =
        typeof input === "string"
          ? input
          : input instanceof URL
            ? input.href
            : input.url;
      expect(url).toMatch(
        new RegExp(
          `/api/v1/conversations/${conversationId}/runs/run-1/send-now$`,
        ),
      );
      expect(init?.method).toBe("POST");
      return new Headers(init?.headers).get("idempotency-key");
    });
    expect(keys[0]).toBeTruthy();
    expect(keys[1]).toBe(keys[0]);
    expect(result.current.cancelling).toBe(false);

    fetch.mockClear();
    const idle = { ...emptyTranscript(), sandbox: "ready" as const };
    const { result: quiet } = renderHook(() =>
      useActions(conversationId, idle),
    );
    let none: unknown;
    await act(async () => {
      none = await quiet.current.sendNow();
    });
    expect(fetch).not.toHaveBeenCalled();
    expect(none).toBe(false);
  });
});

// WEB-U-617, found by the review of its first version: Send now always starts the next run, and Stop stayed busy for it
// until the long history was in (27 s on a slow line).
it("WEB-U-617 Send now while the history loads asks for the run that goes, and leaves Stop free for the next", async () => {
  answer(false);
  vi.spyOn(api, "conversation").mockResolvedValue({
    run_status: "running",
    run_id: "run-9",
  } as Conversation);
  const old = {
    ...emptyTranscript(),
    run: { id: "run-1", status: "running" as const },
  };
  const opening = {
    ...emptyTranscript(),
    sandbox: "busy" as const,
    run: { id: null, status: "running" as const },
  };
  const { result } = renderHook(() =>
    useActions(conversationId, old, null, undefined, opening),
  );
  await act(() => result.current.sendNow());
  const asked = vi
    .mocked(fetch)
    .mock.calls.map(([url]) =>
      url instanceof Request ? url.url : String(url),
    );
  expect(asked).toEqual([expect.stringMatching(/\/runs\/run-9\/send-now$/)]);
  expect(result.current.cancelling).toBe(false);
  await act(() => result.current.stop());
  expect(result.current.cancelling).toBe(true);
});
