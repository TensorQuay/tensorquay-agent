import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation } from "../protocol/generated/api";
import { LIMITS } from "../test/user";

import { ConversationPage } from "./ConversationPage";

// WEB-U-557 (18.3.1): a task's page read that the browser cut, as Chromium does with net::ERR_NETWORK_CHANGED when
// the machine's network interfaces change (each sandbox's network on a host the browser shares), is tried again
// before the page says anything; a refusal or a server error is not, so a missing task still says so at once.
// WEB-E2E-018 failed on CI this way (30 Nov 2026): the reload's GET of the task was cut, and the page said "The
// server could not be reached".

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
    {
      ...admin,
      disabled: false,
      created_at: stamp,
      last_active_at: null,
      reset_pending_until: null,
    },
    {
      id: owner,
      email: "colleague@example.invalid",
      role: "member",
      disabled: false,
      created_at: stamp,
      last_active_at: null,
      reset_pending_until: null,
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

/** The page's reads; `cut` names how many times each path fails as a cut connection does, before it answers. */
function serve(
  cut: Record<string, number>,
  refuse?: { path: string; status: number },
) {
  const left = { ...cut };
  fetch.mockImplementation((input) => {
    const url = target(input);
    if ((left[url] ?? 0) > 0) {
      left[url] = (left[url] ?? 0) - 1;
      return Promise.reject(new TypeError("Failed to fetch"));
    }
    if (refuse && url === refuse.path)
      return Promise.resolve(
        Response.json(
          { code: "internal", message: "x", retryable: true },
          { status: refuse.status },
        ),
      );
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
});
afterEach(() => vi.unstubAllGlobals());

describe("WEB-U-557 a read the browser cut is tried again", () => {
  it("opens the task when its read was cut once", async () => {
    serve({ [`/api/v1/conversations/${task.id}`]: 1 });
    show();
    expect(
      await screen.findByRole("heading", { level: 1, name: "Private task" }),
    ).toBeInTheDocument();
    expect(screen.queryByText(/could not be reached/)).toBeNull();
    expect(reads(`/api/v1/conversations/${task.id}`)).toBe(2);
  });

  it("opens the task when the sign-in read was cut once", async () => {
    serve({ "/api/v1/auth/me": 1 });
    show();
    expect(
      await screen.findByRole("heading", { level: 1, name: "Private task" }),
    ).toBeInTheDocument();
    expect(reads("/api/v1/auth/me")).toBe(2);
  });

  it("says the server can't be reached after three cut reads, and no sooner", async () => {
    serve({ [`/api/v1/conversations/${task.id}`]: 9 });
    show();
    expect(
      await screen.findByText(
        "The server could not be reached. Please try again.",
        undefined,
        {
          timeout: 5000,
        },
      ),
    ).toBeInTheDocument();
    expect(reads(`/api/v1/conversations/${task.id}`)).toBe(3);
  });

  it("never reads again after the server's own error", async () => {
    serve({}, { path: `/api/v1/conversations/${task.id}`, status: 500 });
    show();
    expect(await screen.findByRole("alert")).toBeInTheDocument();
    expect(reads(`/api/v1/conversations/${task.id}`)).toBe(1);
  });
});
