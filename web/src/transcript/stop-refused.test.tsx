import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { english } from "../i18n/translate";
import { conversationId } from "../test/frames";

import { notStopped } from "./action-failure";
import { emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useActions } from "./use-actions";

/** What the gateway answers by the request's last word; anything else is taken. */
let refused: Record<string, string>;
beforeEach(() => {
  refused = {};
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>((input) => {
      const url = input instanceof Request ? input.url : input.toString();
      const word = url.split("/").at(-1) ?? "";
      const code = refused[word];
      return Promise.resolve(
        code
          ? Response.json(
              { error: { code, message: "No.", retryable: false } },
              { status: 409 },
            )
          : Response.json(
              { accepted: true, conversation_id: conversationId },
              { status: 202 },
            ),
      );
    }),
  );
});
afterEach(() => vi.unstubAllGlobals());

const running: Transcript = {
  ...emptyTranscript(),
  sandbox: "ready",
  run: { id: "run-1", status: "running" },
};
const page = () =>
  renderHook(
    ({ transcript }: { transcript: Transcript }) =>
      useActions(conversationId, transcript),
    { initialProps: { transcript: running } },
  );

// F213, tried on a real installation on 25 Dec 2026: with a message refused before, a refused Stop said nothing new.
describe("WEB-U-796 the newest refusal is the one the page says", () => {
  it("a Stop's and a Send now's after a message's, and a message's after theirs", async () => {
    refused = {
      messages: "messages_waiting",
      cancel: "busy",
      "send-now": "conflict",
    };
    const { result } = page();
    const code = () =>
      result.current.error instanceof ApiError
        ? result.current.error.code
        : null;
    await act(() => result.current.send("One more."));
    expect(code()).toBe("messages_waiting");
    expect(result.current.stopRefused).toBeNull();
    await act(() => result.current.stop());
    expect(code()).toBe("busy");
    expect(result.current.stopRefused?.name).toBe("composer.stop");
    await act(() => result.current.sendNow());
    expect(code()).toBe("conflict");
    expect(result.current.stopRefused?.name).toBe("composer.stopAndSendNow");
    await act(() => result.current.stop());
    expect(code()).toBe("busy");
    await act(() => result.current.send("One more."));
    expect(code()).toBe("messages_waiting");
    expect(result.current.stopRefused).toBeNull();
    // The card reads the message's own, whatever came after it.
    await act(() => result.current.stop());
    expect(result.current.refused).toMatchObject({ code: "messages_waiting" });
  });

  it("goes with the run it was for, with a newer notice, and once Stop is taken", async () => {
    refused = { cancel: "busy" };
    const { result, rerender } = page();
    await act(() => result.current.stop());
    expect(result.current.stopRefused).not.toBeNull();
    rerender({ transcript: { ...running, banner: { failureOf: "internal" } } });
    expect(result.current.stopRefused).toBeNull();
    rerender({ transcript: running });
    expect(result.current.stopRefused).not.toBeNull();
    rerender({
      transcript: { ...running, run: { id: "run-1", status: "completed" } },
    });
    expect(result.current.stopRefused).toBeNull();
    rerender({ transcript: running });
    refused = {};
    await act(() => result.current.stop());
    expect(result.current.stopRefused).toBeNull();
    expect(result.current.error).toBeNull();
  });

  it("says that the agent may still be working; without an answer, what the error says", () => {
    const busy = new ApiError(429, "busy", "Private diagnostic");
    expect(notStopped({ name: "composer.stop", error: busy }, english)).toBe(
      "“Stop” didn't go through, so the agent may still be working. Try again.",
    );
    expect(
      notStopped({ name: "composer.stopAndSendNow", error: busy }, english),
    ).toBe(
      "“Stop and send now” didn't go through, so the agent may still be working. Try again.",
    );
    const network = new ApiError(0, "network", "Private diagnostic");
    expect(notStopped({ name: "composer.stop", error: network }, english)).toBe(
      network,
    );
  });
});
