import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation, Workspace } from "../protocol/generated/api";
import { ready } from "../test/frames";
import { templates } from "../test/templates";
import { shellData, workspace } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";

const taskId = "0195d8c0-0000-7000-8000-0000000000c1";
const holderId = "0195d8c0-0000-7000-8000-0000000000c2";
const workspaceId = "0195d8c0-0000-7000-8000-0000000000d1";

vi.mock("./use-held", async (importOriginal) => ({
  gatewayTurn: (await importOriginal<typeof import("./use-held")>())
    .gatewayTurn,
  useHeldMessages: () => ({
    held: [],
    waiting: [],
    listed: null,
    dropped: [],
    wakeWaiting: false,
    briefWaiting: false,
    gatewayAt: 0,
    notice: null,
    remove: vi.fn(),
    refresh: vi.fn(),
  }),
}));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: "0195d8c0-0000-7000-8000-000000000009",
      email: "me@example.invalid",
      role: "member",
      round: 1,
      internet: "none",
      limits: {
        upload_bytes: 1,
        uploads_bytes: 1,
        preview_html_bytes: 1,
        preview_pdf_bytes: 1,
        preview_sheet_bytes: 1,
      },
      features: { agent_teams: false },
    },
  }),
}));

/** The browser's event stream: opened by the page; each test sends what it replays. */
class Stream extends EventTarget {
  static opened: Stream[] = [];
  readyState = 0;
  constructor(readonly url: string) {
    super();
    Stream.opened.push(this);
  }
  close() {
    this.readyState = 2;
  }
  open() {
    this.readyState = 1;
    this.dispatchEvent(new Event("open"));
  }
  send(value: unknown) {
    this.dispatchEvent(
      new MessageEvent("message", { data: JSON.stringify(value) }),
    );
  }
}

const task: Conversation = {
  id: taskId,
  owner_id: "0195d8c0-0000-7000-8000-000000000009",
  title: "Tidy the reports",
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "person",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  last_activity_at: "2026-01-01T00:00:00Z",
  workspace_id: workspaceId,
  mcp_servers: [],
  connectors: [],
  run_status: "idle",
  team: null,
};
async function show(conversation: Conversation, frames: unknown[]) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache, []);
  cache.setQueryData(["models"], { items: [] });
  cache.setQueryData(["conversation", conversation.id], conversation);
  render(<LiveConversation conversation={conversation} />, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    ),
  });
  const stream = Stream.opened[0];
  // The gateway closes a replay that had events with the task's current state (WEB-U-580).
  const replayed = frames.some(
    (value) => (value as { type?: string }).type === "event",
  );
  const closing = frames.find(
    (value) => (value as { type?: string }).type === "session.ready",
  );
  await act(async () => {
    stream?.open();
    for (const value of frames) stream?.send(value);
    if (replayed && closing) stream?.send({ ...closing, resumed: true });
    await Promise.resolve();
  });
}

beforeEach(() => {
  Stream.opened = [];
  vi.stubGlobal("EventSource", Stream);
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
  vi.spyOn(api, "keyUses").mockResolvedValue({ items: [], next: null });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const waits = [
  {
    ...ready,
    conversation_id: taskId,
    sandbox: { backend: "docker", state: "queued" },
    queue: { ahead: 0, reason: "workspace" },
  },
];
const held = (lease: Partial<NonNullable<Workspace["lease"]>>) =>
  workspace({
    id: workspaceId,
    lease: {
      conversation_id: holderId,
      title: "Watch the shop's messages",
      running: false,
      pinned: false,
      watching: true,
      ...lease,
    },
  });
const general =
  "Another task is using this workspace; this one starts when that one finishes. You can reply once it starts.";

// WEB-U-776 (decided on 25 Dec 2026): a watching task keeps its workspace until its watchers are stopped, for days if
// need be, so "starts when that one finishes" would have the person wait for nothing.
describe("WEB-U-776 a task waiting for a workspace that a watching task holds", () => {
  it("names the watching task and what ends the wait", async () => {
    const read = vi.spyOn(api, "workspace").mockResolvedValue(held({}));
    await show(task, waits);
    await waitFor(() =>
      expect(
        screen.getByText(
          "“Watch the shop's messages” is watching in this workspace; this task starts once its watchers are stopped. You can reply once it starts.",
        ),
      ).toBeVisible(),
    );
    expect(read).toHaveBeenCalledWith(workspaceId, expect.anything());
    expect(screen.queryByText(general)).toBeNull();
  });

  it("names nobody's title when the watching task is another person's", async () => {
    vi.spyOn(api, "workspace").mockResolvedValue(held({ title: null }));
    await show(task, waits);
    await waitFor(() =>
      expect(
        screen.getByText(
          "Another person's task is watching in this workspace; this task starts once its watchers are stopped. You can reply once it starts.",
        ),
      ).toBeVisible(),
    );
  });

  it("keeps the general words while the holder only works, and when the workspace can't be read", async () => {
    const read = vi
      .spyOn(api, "workspace")
      .mockResolvedValue(held({ running: true, watching: false }));
    await show(task, waits);
    await waitFor(() => expect(read).toHaveBeenCalled());
    await act(() => Promise.resolve());
    expect(screen.getByText(general)).toBeVisible();
    cleanup();
    Stream.opened = [];
    read.mockRejectedValue(new Error("away"));
    await show(task, waits);
    await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
    await act(() => Promise.resolve());
    expect(screen.getByText(general)).toBeVisible();
  });

  it("follows a holder that starts to watch while this task waits", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      const read = vi
        .spyOn(api, "workspace")
        .mockResolvedValue(held({ running: true, watching: false }));
      await show(task, waits);
      await waitFor(() => expect(read).toHaveBeenCalledOnce());
      expect(screen.getByText(general)).toBeVisible();
      read.mockResolvedValue(held({}));
      await act(() => vi.advanceTimersByTimeAsync(15_000));
      await waitFor(() =>
        expect(screen.getByText(/^“Watch the shop's messages”/)).toBeVisible(),
      );
    } finally {
      vi.useRealTimers();
    }
  });

  it("never reads the workspace for a task that waits for a slot", async () => {
    const read = vi.spyOn(api, "workspace").mockResolvedValue(held({}));
    await show(task, [{ ...waits[0], queue: { ahead: 1, reason: "slot" } }]);
    expect(read).not.toHaveBeenCalled();
  });
});
