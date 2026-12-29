import { act, renderHook } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { conversationId } from "../test/frames";
import { problem } from "../test/workspaces";
import { returnText } from "../unsent/restore";

import { emptyTranscript } from "./reducer";
import { unanswered } from "./unanswered";
import { useActions } from "./use-actions";

vi.mock("../unsent/restore", () => ({ returnText: vi.fn() }));
const TEXT = "Order 12 oak chairs";
const FILES = ["uploads/chairs.csv"];
const accepted = (id: string, status: string) =>
  Response.json(
    {
      accepted: true,
      conversation_id: conversationId,
      message_id: id,
      held: false,
    },
    { status: 202, headers: { "x-tqa-execution-status": status } },
  );
const cut = () => problem(502, "bad_gateway");

/** What was sent, by key, and the page's hook; each request gets the next answer. */
function page(answers: (() => Response)[]) {
  const sent: { key: string | null; body: unknown }[] = [];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>((_, init) => {
      sent.push({
        key: new Headers(init?.headers).get("idempotency-key"),
        body: JSON.parse(init?.body as string),
      });
      return Promise.resolve(
        answers.shift()?.() ?? problem(500, "asked_too_often"),
      );
    }),
  );
  const transcript = { ...emptyTranscript(), sandbox: "queued" as const };
  const hook = renderHook(() => useActions(conversationId, transcript));
  const send = async (again = false) => {
    let took: boolean | undefined;
    await act(async () => {
      took = await hook.result.current.send(TEXT, FILES, again);
    });
    return took;
  };
  return { ...hook, sent, send };
}

beforeEach(() => {
  unanswered.clear();
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

// WEB-U-873 (found by a reading on 28 Dec 2026): a message without a clear answer had arrived, waited and was cancelled.
// Sent again, its key only got the cancelled one's answer: the box was emptied and nothing was ever sent.
describe("WEB-U-873 the same words sent again after their message was cancelled", () => {
  it.each([false, true])(
    "go out once, as a message of their own, with their files (from a card: %s)",
    async (again) => {
      const { result, sent, send } = page([
        cut,
        () => accepted("7", "cancelled"),
        () => accepted("8", "queued"),
      ]);
      expect(await send(again)).toBe(false);
      expect(await send(again)).toBe(true);
      expect(sent).toHaveLength(3);
      expect(sent[1]?.key).toBe(sent[0]?.key);
      expect(sent[2]?.key).not.toBe(sent[0]?.key);
      expect(sent[2]?.body).toMatchObject({
        text: TEXT,
        attachments: FILES,
      });
      expect(result.current.prompt).toMatchObject({ text: TEXT, message: "8" });
      expect(result.current.draft).toBe("");
      expect(unanswered.size).toBe(0);
    },
  );

  it("stay in the box while the new one has no clear answer, and go on with its key", async () => {
    const { result, sent, send } = page([
      cut,
      () => accepted("7", "cancelled"),
      cut,
      () => accepted("8", "queued"),
    ]);
    await send();
    expect(await send()).toBe(false);
    expect(result.current.draft).toBe(TEXT);
    expect(result.current.prompt?.failure).toBeTruthy();
    expect(await send()).toBe(true);
    expect(sent).toHaveLength(4);
    expect(sent[3]?.key).toBe(sent[2]?.key);
  });

  it("aren't sent again by the page itself: cancelled after the one press, they are done with", async () => {
    vi.useFakeTimers();
    let answer: (value: Response) => void = () => undefined;
    const { result, sent, unmount } = page([]);
    vi.mocked(fetch).mockImplementationOnce((_, init) => {
      sent.push({
        key: new Headers(init?.headers).get("idempotency-key"),
        body: null,
      });
      return new Promise((settle) => {
        answer = settle;
      });
    });
    void result.current.send(TEXT, FILES);
    await vi.advanceTimersByTimeAsync(0);
    unmount();
    vi.mocked(fetch).mockImplementation((input, init) => {
      if ((input as string).endsWith("/messages"))
        sent.push({
          key: new Headers(init?.headers).get("idempotency-key"),
          body: null,
        });
      return Promise.resolve(accepted("7", "cancelled"));
    });
    answer(cut());
    await vi.dynamicImportSettled();
    await vi.advanceTimersByTimeAsync(20_000);
    expect(new Set(sent.map(({ key }) => key)).size).toBe(1);
    expect(sent).toHaveLength(2);
    expect(unanswered.size).toBe(0);
  });

  it("pressed again by a person who then left, the words come back instead of going out unseen", async () => {
    let answer: (value: Response) => void = () => undefined;
    const { result, sent, send, unmount } = page([cut]);
    await send();
    vi.mocked(fetch).mockImplementationOnce((_, init) => {
      sent.push({
        key: new Headers(init?.headers).get("idempotency-key"),
        body: null,
      });
      return new Promise((settle) => {
        answer = settle;
      });
    });
    const pressed = result.current.send(TEXT, FILES);
    await vi.waitFor(() => {
      expect(sent).toHaveLength(2);
    });
    unmount();
    answer(accepted("7", "cancelled"));
    expect(await pressed).toBe(false);
    await vi.waitFor(() => {
      expect(returnText).toHaveBeenCalledWith(
        `task:${conversationId}`,
        TEXT,
        true,
      );
    });
    expect(sent).toHaveLength(2);
    expect(unanswered.size).toBe(0);
  });
});
