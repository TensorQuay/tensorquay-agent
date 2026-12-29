import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, renderHook } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { fakeGateway, problem, task } from "../test/workspaces";

import { useFirstMessage } from "./use-first-message";

const push = vi.fn();
vi.mock("next/navigation", () => ({ useRouter: () => ({ push }) }));

const FIRST = task(
  "0195d8c0-0000-7000-8000-0000000000f1",
  "0195d8c0-0000-7000-8000-0000000000e1",
);
const SECOND = task(
  "0195d8c0-0000-7000-8000-0000000000f2",
  "0195d8c0-0000-7000-8000-0000000000e2",
);
const taken = (id: string) => () =>
  Response.json(
    { accepted: true, conversation_id: id, message_id: "1", held: false },
    { status: 202 },
  );

/** Two tasks are made in turn; what the first one answers its message is the case's. */
function start(
  answer: () => Response,
  remove = () => new Response(null, { status: 204 }),
) {
  const made = [FIRST, SECOND];
  const gateway = fakeGateway({
    "POST /api/v1/conversations": () =>
      Response.json(made.shift(), { status: 201 }),
    [`POST /api/v1/conversations/${FIRST.id}/messages`]: answer,
    [`POST /api/v1/conversations/${SECOND.id}/messages`]: taken(SECOND.id),
    [`DELETE /api/v1/conversations/${FIRST.id}`]: remove,
  });
  vi.stubGlobal("fetch", gateway.fetch);
  const cache = new QueryClient();
  const read = vi.spyOn(cache, "invalidateQueries");
  const page = renderHook(() => useFirstMessage("local", "workstation"), {
    wrapper: ({ children }: { children: ReactNode }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    ),
  });
  const asked = () =>
    gateway.calls.map(
      (call) => `${call.method} ${call.url.replace("/api/v1/", "")}`,
    );
  return { page, asked, read, cache };
}
const send = async (
  page: ReturnType<typeof start>["page"],
  attach?: (id: string, workspace?: string) => Promise<string[] | null>,
) => {
  await act(async () => {
    await page.result.current.send("Add the new chairs", attach);
  });
};

afterEach(() => {
  vi.unstubAllGlobals();
  push.mockReset();
});

// F176 (24 Dec 2026): the task is made before its first message is sent. A message refused left it in the list, empty, and
// each further try with another model left one more.
describe("WEB-U-802 a new task whose first message is refused", () => {
  it("doesn't stay in the list; the reason stands, and Retry makes a task again", async () => {
    const { page, asked, read } = start(() =>
      problem(409, "model_settings_invalid"),
    );
    await send(page);
    expect(asked()).toEqual([
      "POST conversations",
      `POST conversations/${FIRST.id}/messages`,
      `DELETE conversations/${FIRST.id}`,
    ]);
    expect(read).toHaveBeenCalledWith({ queryKey: ["conversations"] });
    expect(page.result.current.error).toMatchObject({
      code: "model_settings_invalid",
    });
    expect(push).not.toHaveBeenCalled();
    await send(page);
    expect(asked().slice(3)).toEqual([
      "POST conversations",
      `POST conversations/${SECOND.id}/messages`,
    ]);
    expect(push).toHaveBeenCalledWith(`/c/${SECOND.id}`, { scroll: false });
  });

  it("stays when its message may have arrived, or its environment didn't start: Retry goes on with it", async () => {
    for (const answer of [
      () => problem(502, "bad_gateway"),
      () =>
        Response.json(
          {
            accepted: true,
            conversation_id: FIRST.id,
            message_id: "1",
            held: false,
          },
          { status: 202, headers: { "x-tqa-execution-status": "failed" } },
        ),
    ]) {
      const { page, asked } = start(answer);
      await send(page);
      expect(page.result.current.error).toBeInstanceOf(ApiError);
      await send(page);
      expect(asked()).toEqual([
        "POST conversations",
        `POST conversations/${FIRST.id}/messages`,
        `POST conversations/${FIRST.id}/messages`,
      ]);
      page.unmount();
    }
  });

  it("stays when it is refused after a press whose message it may hold", async () => {
    for (const first of [
      () => problem(502, "bad_gateway"),
      () =>
        Response.json(
          {
            accepted: true,
            conversation_id: FIRST.id,
            message_id: "1",
            held: false,
          },
          { status: 202, headers: { "x-tqa-execution-status": "failed" } },
        ),
    ]) {
      const answers = [first, () => problem(409, "model_settings_invalid")];
      const { page, asked } = start(
        () => answers.shift()?.() ?? problem(500, "asked_too_often"),
      );
      await send(page);
      await send(page);
      expect(asked()).toEqual([
        "POST conversations",
        `POST conversations/${FIRST.id}/messages`,
        `POST conversations/${FIRST.id}/messages`,
      ]);
      expect(page.result.current.error).toMatchObject({
        code: "model_settings_invalid",
      });
      page.unmount();
    }
  });

  it("says the refusal, not that the empty task couldn't be deleted", async () => {
    const { page } = start(
      () => problem(409, "model_settings_invalid"),
      () => problem(503, "store_unavailable"),
    );
    await send(page);
    expect(page.result.current.error).toMatchObject({
      code: "model_settings_invalid",
    });
  });

  it("asks for its files again for the next task, and names the place they go to", async () => {
    const { page } = start(() => problem(409, "model_settings_invalid"));
    const attach = vi.fn<
      (task: string, workspace?: string) => Promise<string[]>
    >(() => Promise.resolve(["uploads/plan.pdf"]));
    await send(page, attach);
    await send(page, attach);
    expect(attach.mock.calls).toEqual([
      [FIRST.id, FIRST.workspace_id],
      [SECOND.id, SECOND.workspace_id],
    ]);
  });
});

// Broken on purpose on 27 December 2026, and no test noticed it: without its number the message stood on the page twice.
describe("WEB-U-855 a new task's first message goes to its page with the gateway's number", () => {
  it("and with its words", async () => {
    const { page, cache } = start(taken(FIRST.id));
    await send(page);
    expect(push).toHaveBeenCalledWith(`/c/${FIRST.id}`, { scroll: false });
    expect(cache.getQueryData(["first-message", FIRST.id])).toMatchObject({
      id: "1",
      text: "Add the new chairs",
    });
  });
});

// WEB-U-873 (found by a reading on 28 Dec 2026): the first message had arrived without a clear answer, waited in the new
// task and was cancelled there. Retry only got the cancelled one's answer, and the task opened without the words.
describe("WEB-U-873 a first message sent again after it was cancelled", () => {
  const answer = (id: string, status: string) => () =>
    Response.json(
      {
        accepted: true,
        conversation_id: FIRST.id,
        message_id: id,
        held: false,
      },
      { status: 202, headers: { "x-tqa-execution-status": status } },
    );
  it("without a clear answer once more, it goes on with its new key", async () => {
    const keys: (string | null)[] = [];
    const answers = [
      () => problem(502, "bad_gateway"),
      answer("1", "cancelled"),
      () => problem(502, "bad_gateway"),
      answer("2", "queued"),
    ];
    const { page } = start(
      () => answers.shift()?.() ?? problem(500, "asked_too_often"),
    );
    const { fetch } = globalThis;
    vi.stubGlobal("fetch", (input: string, init?: RequestInit) => {
      if (input.endsWith("/messages"))
        keys.push(new Headers(init?.headers).get("idempotency-key"));
      return fetch(input, init);
    });
    await send(page);
    await send(page);
    expect(push).not.toHaveBeenCalled();
    await send(page);
    expect(keys).toHaveLength(4);
    expect(keys[1]).toBe(keys[0]);
    expect(keys[2]).not.toBe(keys[1]);
    expect(keys[3]).toBe(keys[2]);
    expect(push).toHaveBeenCalledWith(`/c/${FIRST.id}`, { scroll: false });
  });

  it("goes out once, as a message of its own, with its files", async () => {
    const answers = [
      () => problem(502, "bad_gateway"),
      answer("1", "cancelled"),
      answer("2", "queued"),
    ];
    const { page, asked, cache } = start(
      () => answers.shift()?.() ?? problem(500, "asked_too_often"),
    );
    const attach = () => Promise.resolve(["uploads/chairs.csv"]);
    await send(page, attach);
    expect(push).not.toHaveBeenCalled();
    await send(page, attach);
    const message = `POST conversations/${FIRST.id}/messages`;
    expect(asked()).toEqual(["POST conversations", message, message, message]);
    expect(cache.getQueryData(["first-message", FIRST.id])).toEqual({
      id: "2",
      text: "Add the new chairs",
    });
    expect(push).toHaveBeenCalledWith(`/c/${FIRST.id}`, { scroll: false });
  });
});
