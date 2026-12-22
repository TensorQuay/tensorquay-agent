import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiClient } from "./client";

afterEach(() => {
  vi.useRealTimers();
});

/** A client whose requests never answer, and the signal of the one it sent. */
function waiting() {
  const fetch = vi.fn<typeof globalThis.fetch>(
    () => new Promise<Response>(() => {}),
  );
  const client = new ApiClient({
    fetch,
    redirect: vi.fn(),
    currentPath: () => "/",
  });
  const signal = () => fetch.mock.calls[0]?.[1]?.signal;
  return { client, signal };
}

// TEST: WEB-U-595
// A sign-in and the account answer may wait on three store calls at the gateway (GW-I-442): 60 s and 30 s with the
// defaults, the password check included for a sign-in. The web waits 2 s longer, so the gateway's own answer, a 504
// included, arrives before the web gives up.
describe("WEB-U-595 sign-in and the account answer wait past the gateway's bound", () => {
  it("a sign-in waits 62 s", () => {
    vi.useFakeTimers();
    const { client, signal } = waiting();
    void client
      .login({ email: "ana@example.invalid", password: "x" })
      .catch(() => undefined);
    // Past a plain request's 10 s and the gateway's own 60 s: still waiting.
    vi.advanceTimersByTime(61_000);
    expect(signal()?.aborted).toBe(false);
    vi.advanceTimersByTime(2_000);
    expect(signal()?.aborted).toBe(true);
  });

  it("the account answer waits 32 s", () => {
    vi.useFakeTimers();
    const { client, signal } = waiting();
    void client.me().catch(() => undefined);
    vi.advanceTimersByTime(31_000);
    expect(signal()?.aborted).toBe(false);
    vi.advanceTimersByTime(2_000);
    expect(signal()?.aborted).toBe(true);
  });
});
