import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, within } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation } from "../protocol/generated/api";
import { readAgain } from "../test/read-again";
import { LIMITS } from "../test/user";

import { ConversationPage } from "./ConversationPage";

const id = "0195d8c0-0000-7000-8000-0000000000aa";
const conversation: Conversation = {
  id,
  owner_id: "0195d8c0-0000-7000-8000-000000000001",
  title: "Workspace review",
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "message",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  last_activity_at: "2026-01-01T00:00:00Z",
  workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
  mcp_servers: [],
  connectors: [],
  team: null,
};
const fetch = vi.fn<typeof globalThis.fetch>();
beforeEach(() => {
  fetch.mockReset();
  fetch.mockImplementation((input) => {
    const url = typeof input === "string" ? input : (input as Request).url;
    if (url === "/api/v1/auth/me")
      return Promise.resolve(
        Response.json({
          id: "0195d8c0-0000-7000-8000-000000000001",
          email: "member@example.invalid",
          role: "member",
          internet: "none",
          limits: LIMITS,
          features: { agent_teams: false },
        }),
      );
    return Promise.resolve(
      Response.json(
        { code: "internal", message: "x", retryable: true },
        { status: 500 },
      ),
    );
  });
  vi.stubGlobal("fetch", fetch);
});
afterEach(() => vi.unstubAllGlobals());

// A task that can't load kept only a red line and a full-width bar. The header stays, and the transcript
// area says one sentence with a normal-size Try again.
describe("WEB-U-017 a task that could not load", () => {
  // A pass over the pages before 17.0: a member opening another's task through a shared workspace is refused 403
  // forbidden. It reads as a 404 does, so the page never hints that the task exists, and offers no Try again that can't
  // help.
  it.each([
    [404, "not_found"],
    [403, "forbidden"],
  ] as const)(
    "says a task that doesn't exist, or can't be opened, in words (%i)",
    async (status, code) => {
      fetch.mockImplementation((input) => {
        const url = typeof input === "string" ? input : (input as Request).url;
        return Promise.resolve(
          url === "/api/v1/auth/me"
            ? Response.json({
                id: "0195d8c0-0000-7000-8000-000000000001",
                email: "member@example.invalid",
                role: "member",
                internet: "none",
                limits: LIMITS,
                features: { agent_teams: false },
              })
            : Response.json(
                { code, message: "x", retryable: false },
                { status },
              ),
        );
      });
      render(
        <QueryClientProvider
          client={
            new QueryClient({ defaultOptions: { queries: { retry: false } } })
          }
        >
          <ConversationPage id={id} />
        </QueryClientProvider>,
      );
      expect(await screen.findByRole("alert")).toHaveTextContent(
        "This task doesn't exist, or you can't open it.",
      );
      expect(screen.queryByRole("button", { name: "Try again" })).toBeNull();
      // Not a dead end.
      expect(screen.getByRole("link", { name: "New task" })).toHaveAttribute(
        "href",
        "/",
      );
      expect(
        screen.getByRole("button", { name: "Go to your tasks" }),
      ).toBeVisible();
    },
  );

  // Found on 16 Dec 2026: while the gateway restarted behind a company's own proxy, one check in the background failed,
  // and the whole open task gave way to "The server had a problem.", with what the person had typed.
  it("WEB-U-622 keeps an open task when a later read fails, and takes it away when the task is gone", async () => {
    vi.stubGlobal(
      "EventSource",
      class extends EventTarget {
        readyState = 0;
        close = () => undefined;
      },
    );
    let refuse: number | null = null;
    let only = "";
    fetch.mockImplementation((input) => {
      const url = typeof input === "string" ? input : (input as Request).url;
      if (refuse !== null && url.includes(only))
        return Promise.resolve(
          refuse === 404
            ? Response.json(
                { code: "not_found", message: "x", retryable: false },
                { status: 404 },
              )
            : new Response("<h1>502 Bad Gateway</h1>", { status: refuse }),
        );
      if (url === "/api/v1/auth/me")
        return Promise.resolve(
          Response.json({
            id: conversation.owner_id,
            email: "member@example.invalid",
            role: "member",
            internet: "none",
            limits: LIMITS,
            features: { agent_teams: false },
          }),
        );
      return Promise.resolve(
        url === `/api/v1/conversations/${conversation.id}`
          ? Response.json(conversation)
          : Response.json({ items: [], next_cursor: null }),
      );
    });
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    render(
      <QueryClientProvider client={cache}>
        <ConversationPage id={conversation.id} />
      </QueryClientProvider>,
    );
    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "Not sent yet" } });
    refuse = 502;
    for (const key of [["conversation", conversation.id], ["session"]]) {
      await readAgain(cache, key);
      expect(cache.getQueryState(key)?.status).toBe("error");
      expect(screen.getByRole("textbox", { name: "Message" })).toBe(box);
      expect(box).toHaveValue("Not sent yet");
    }
    refuse = null;
    await readAgain(cache, ["session"]);
    expect(screen.getByRole("textbox", { name: "Message" })).toBe(box);
    refuse = 404;
    only = "/conversations/";
    // And it doesn't come back from what the page kept of it.
    await readAgain(cache, ["conversation", conversation.id]);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "This task doesn't exist, or you can't open it.",
    );
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    // Nor while the gateway can't answer after that: only a read that shows it brings it back.
    refuse = 502;
    await readAgain(cache, ["conversation", conversation.id]);
    expect(screen.getByRole("alert")).toHaveTextContent(
      "This task doesn't exist, or you can't open it.",
    );
    expect(screen.queryByRole("textbox", { name: "Message" })).toBeNull();
    refuse = null;
    await readAgain(cache, ["conversation", conversation.id]);
    expect(screen.getByRole("textbox", { name: "Message" })).toBeVisible();
  });

  it("keeps the task header and says so in the transcript's place, with Try again", async () => {
    render(
      <QueryClientProvider
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <ConversationPage id={id} />
      </QueryClientProvider>,
    );
    const failure = await screen.findByRole("alert");
    const bar = screen.getByRole("region", { name: "Task header" });
    expect(within(bar).getByRole("heading", { level: 1 })).toHaveTextContent(
      "Task",
    );
    expect(failure.closest(".conversation-failure")).not.toBeNull();
    const retry = screen.getByRole("button", { name: "Try again" });
    expect(retry.closest(".conversation-failure")).not.toBeNull();
    const calls = fetch.mock.calls.length;
    fireEvent.click(retry);
    await vi.waitFor(() =>
      expect(fetch.mock.calls.length).toBeGreaterThan(calls),
    );
  });
});
