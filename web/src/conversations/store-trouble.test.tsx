import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation } from "../protocol/generated/api";
import { LIMITS } from "../test/user";

import { ConversationPage, STORE_AGAIN_MS } from "./ConversationPage";

// WEB-U-673 (the database-stops design, D6; found in review on 21 Dec 2026): while the database was gone an open task
// said "Something went wrong" or "Loading task" and stayed so after the database came back. It says why, by the
// answer's reason, keeps a Try again, and reads the task again by itself until it answers.

const stamp = "2026-01-01T00:00:00Z";
const admin = {
  id: "0195d8c0-0000-7000-8000-000000000001",
  email: "admin@example.invalid",
  role: "admin",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};
const owner = "0195d8c0-0000-7000-8000-000000000002";
const task: Conversation = {
  id: "0195d8c0-0000-7000-8000-0000000000a1",
  owner_id: owner,
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "message",
  backend: "docker",
  state: "active",
  created_at: stamp,
  updated_at: stamp,
  last_activity_at: stamp,
  workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
  mcp_servers: [],
  connectors: [],
  team: null,
};
const users = {
  items: [
    { ...admin, disabled: false, created_at: stamp, last_active_at: null },
    {
      id: owner,
      email: "colleague@example.invalid",
      role: "member",
      disabled: false,
      created_at: stamp,
      last_active_at: null,
    },
  ],
};
const target = (input: RequestInfo | URL) =>
  typeof input === "string"
    ? input
    : input instanceof URL
      ? input.href
      : input.url;
const fetch = vi.fn<typeof globalThis.fetch>();
const reads = (path: string) =>
  fetch.mock.calls.filter(([url]) => target(url) === path).length;

/** The page's reads: `gone` names how many times each path answers 503 store_unavailable with `reason`. */
function serve(gone: Record<string, number>, reason: string) {
  const left = { ...gone };
  fetch.mockImplementation((input) => {
    const url = target(input);
    if ((left[url] ?? 0) > 0) {
      left[url] = (left[url] ?? 0) - 1;
      return Promise.resolve(
        Response.json(
          {
            error: {
              code: "store_unavailable",
              message: "event or account store is unavailable",
              retryable: true,
              reason,
            },
          },
          { status: 503, headers: { "retry-after": "1" } },
        ),
      );
    }
    if (url === "/api/v1/auth/me") return Promise.resolve(Response.json(admin));
    if (url === `/api/v1/conversations/${task.id}`)
      return Promise.resolve(Response.json(task));
    if (url === "/api/v1/users") return Promise.resolve(Response.json(users));
    throw new Error(`Unexpected request ${url}`);
  });
}

function show() {
  render(
    <QueryClientProvider
      client={
        new QueryClient({ defaultOptions: { queries: { retry: false } } })
      }
    >
      <ConversationPage id={task.id} />
    </QueryClientProvider>,
  );
}

beforeEach(() => {
  fetch.mockReset();
  vi.stubGlobal("fetch", fetch);
  vi.useFakeTimers({ shouldAdvanceTime: true });
});
afterEach(() => {
  vi.useRealTimers();
  vi.unstubAllGlobals();
});

const later = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(STORE_AGAIN_MS);
  });

describe("WEB-U-673 a task whose database is gone says why and comes back by itself", () => {
  it.each([
    [`/api/v1/conversations/${task.id}`, "disk_full", /no disk space left/],
    ["/api/v1/auth/me", "unreachable", /can't reach its database/],
  ])(
    "says %s's %s, then opens the task once it answers",
    async (path, reason, words) => {
      serve({ [path]: 2 }, reason);
      show();
      const alert = await screen.findByRole("alert");
      expect(alert).toHaveTextContent(words);
      expect(alert).not.toHaveTextContent(/Try again in/);
      expect(screen.getByRole("button", { name: "Try again" })).toBeVisible();
      expect(screen.queryByText("Loading task")).toBeNull();
      // Still gone a moment later: read again by itself, and still said.
      await later();
      expect(reads(path)).toBe(2);
      expect(screen.getByRole("alert")).toHaveTextContent(words);
      // Back: the task opens with no press.
      await later();
      expect(
        await screen.findByRole("heading", { level: 1, name: "Private task" }),
      ).toBeInTheDocument();
      expect(screen.queryByRole("alert")).toBeNull();
    },
  );
});
