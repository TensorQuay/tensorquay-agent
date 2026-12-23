import { act, renderHook } from "@testing-library/react";
import { afterEach, expect, it, vi } from "vitest";

import { conversationId } from "../test/frames";

import { emptyTranscript } from "./reducer";
import { useActions } from "./use-actions";

afterEach(() => vi.unstubAllGlobals());

// WEB-U-753 (found on 23 Dec 2026): a Stop written into a dead connection was answered, and the run went on. Pressed
// again, it had the first press's key, so the gateway repeated its first answer and sent nothing.
it("WEB-U-753 Stop pressed again after its answer is a new Stop; a retry of one that failed is the same", async () => {
  let up = true;
  const fetch = vi.fn<typeof globalThis.fetch>(() =>
    up
      ? Promise.resolve(
          Response.json(
            { accepted: true, conversation_id: conversationId },
            { status: 202 },
          ),
        )
      : Promise.reject(new TypeError("Failed to fetch")),
  );
  vi.stubGlobal("fetch", fetch);
  const running = {
    ...emptyTranscript(),
    sandbox: "ready" as const,
    run: { id: "run-1", status: "running" as const },
  };
  const { result } = renderHook(() => useActions(conversationId, running));
  const pressed = async () => {
    const before = fetch.mock.calls.length;
    await act(() => result.current.stop());
    const sent = fetch.mock.calls.slice(before);
    expect(sent.length).toBeGreaterThan(0);
    const keys = new Set(
      sent.map(([, init]) => new Headers(init?.headers).get("idempotency-key")),
    );
    expect(keys.size).toBe(1);
    return [...keys][0];
  };
  const first = await pressed();
  expect(first).toBeTruthy();
  const second = await pressed();
  expect(second).not.toBe(first);
  up = false;
  const failed = await pressed();
  expect(failed).not.toBe(second);
  up = true;
  expect(await pressed()).toBe(failed);
});
