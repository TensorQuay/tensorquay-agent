import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { parseFrame } from "../protocol/validate";
import { conversationId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
vi.mock("./use-held", () => ({
  useHeldMessages: () => ({
    held: [],
    waiting: [],
    listed: null,
    dropped: [],
    notice: null,
    remove: vi.fn(),
    refresh: vi.fn(),
  }),
}));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({ data: undefined }),
}));

const conversation: Conversation = {
  id: conversationId,
  owner_id: conversationId,
  title: "Clean up sales.csv: remove exact duplicate rows, make every…",
  title_source: "message",
  model_route: "local",
  template: "workstation",
  pinned: false,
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
const titled = () =>
  apply(
    { ...emptyTranscript(), sandbox: "ready" },
    parseFrame(
      JSON.stringify({ type: "task.titled", title: "Sales CSV cleanup" }),
    ),
  );

let fetch: ReturnType<typeof vi.fn>;
beforeEach(() => {
  fetch = vi.fn(() =>
    Promise.resolve(
      Response.json({
        ...conversation,
        title: "Sales CSV cleanup",
        title_source: "model",
      }),
    ),
  );
  vi.stubGlobal("fetch", fetch);
  // The task's stored key uses, read at load (WEB-U-193): not a read of the task these tests count.
  vi.spyOn(api, "keyUses").mockResolvedValue({ items: [], next: null });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function page(
  transcript: Transcript,
  task: Conversation = conversation,
  connection: "live" | "reconnecting" = "live",
  prepare?: (cache: QueryClient) => void,
) {
  vi.mocked(useTranscript).mockReturnValue({ transcript, connection });
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  cache.setQueryData(["conversation", task.id], task);
  prepare?.(cache);
  const view = render(<LiveConversation conversation={task} />, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    ),
  });
  return { cache, view };
}

// A live check before 17.0: the gateway names a task in 3 to 6 words after its first completed run; the page shows
// the name at once, and a person's rename is never replaced.
describe("WEB-U-081 short task titles", () => {
  it("records the name from task.titled without moving the sequence or the transcript", () => {
    const before = { ...emptyTranscript(), sandbox: "ready" as const };
    const after = titled();
    expect(after.title).toBe("Sales CSV cleanup");
    expect(after.lastSeq).toBe(before.lastSeq);
    expect(after.items).toEqual(before.items);
  });

  it("shows the name in the header and the tab, and marks it the model's", async () => {
    const { cache } = page(titled());
    expect(
      await screen.findByRole("heading", {
        level: 1,
        name: "Sales CSV cleanup",
      }),
    ).toBeVisible();
    await waitFor(() =>
      expect(document.title).toBe("Sales CSV cleanup · TensorQuay Agent"),
    );
    expect(
      cache.getQueryData<Conversation>(["conversation", conversationId]),
    ).toMatchObject({ title: "Sales CSV cleanup", title_source: "model" });
  });

  it("refreshes the task list so the sidebar row reads the name too", async () => {
    const spy: { invalidate?: unknown } = {};
    page(titled(), conversation, "live", (cache) => {
      spy.invalidate = vi.spyOn(cache, "invalidateQueries");
    });
    await waitFor(() =>
      expect(spy.invalidate).toHaveBeenCalledWith({
        queryKey: ["conversations"],
      }),
    );
  });

  it("never replaces a title the person chose", async () => {
    const renamed: Conversation = {
      ...conversation,
      title: "Q3 numbers",
      title_source: "person",
    };
    const { cache } = page(titled(), renamed);
    expect(
      await screen.findByRole("heading", { level: 1, name: "Q3 numbers" }),
    ).toBeVisible();
    expect(
      cache.getQueryData<Conversation>(["conversation", conversationId]),
    ).toMatchObject({ title: "Q3 numbers", title_source: "person" });
  });

  it("rereads the task when the stream comes back, since a name sent meanwhile isn't replayed", async () => {
    const { view } = page(
      { ...emptyTranscript(), sandbox: "ready" },
      conversation,
      "reconnecting",
    );
    expect(fetch).not.toHaveBeenCalled();
    vi.mocked(useTranscript).mockReturnValue({
      transcript: { ...emptyTranscript(), sandbox: "ready" },
      connection: "live",
    });
    view.rerender(<LiveConversation conversation={conversation} />);
    await waitFor(() =>
      expect(
        fetch.mock.calls.some(([url]) =>
          String(url).endsWith(`/api/v1/conversations/${conversationId}`),
        ),
      ).toBe(true),
    );
    expect(
      await screen.findByRole("heading", {
        level: 1,
        name: "Sales CSV cleanup",
      }),
    ).toBeVisible();
  });
});

// WEB-U-580: the page opens a task again from the record it kept, and holds the replay of one that ran. A task made in
// this tab was recorded before its first run, as idle.
describe("WEB-U-580 leaving the page puts the task's latest run in its record", () => {
  const started = "2026-01-01T00:01:00Z";
  const ended = "2026-01-01T00:02:00Z";
  const run = (
    status: "running" | "completed" | "failed" | "cancelled",
  ): Transcript => ({
    ...emptyTranscript(),
    sandbox: "ready",
    lastSeq: 2,
    run: { id: "r-1", status },
    runs: {
      "r-1": {
        status,
        startedAt: started,
        finishedAt: status === "running" ? null : ended,
        reason: null,
        code: null,
        providerMessage: null,
        promptTokens: 0,
        completionTokens: 0,
      },
    },
  });
  const kept = (transcript: Transcript, task: Partial<Conversation>) => {
    const opened = { ...conversation, ...task };
    const { cache, view } = page(transcript, opened);
    const record = () =>
      cache.getQueryData<Conversation>(["conversation", conversationId]);
    // The open page reads a run's state by the record it was opened with (WEB-U-414): a run stamped before the end of
    // the one before it, by a sandbox whose clock is behind, would lose its Stop.
    expect(record()).toEqual(opened);
    view.unmount();
    return [record()?.run_status, record()?.last_activity_at];
  };

  it.each(["completed", "failed", "cancelled"] as const)(
    "records a run that %s in a task read before it",
    (status) => {
      expect(kept(run(status), { run_status: "idle" })).toEqual([
        status,
        ended,
      ]);
    },
  );

  it("records a run under way, whatever the task's clock says of an idle record", () => {
    expect(kept(run("running"), { run_status: "idle" })).toEqual([
      "running",
      started,
    ]);
    expect(
      kept(run("running"), { run_status: "idle", last_activity_at: ended }),
    ).toEqual(["running", started]);
    expect(kept(run("running"), { run_status: "completed" })).toEqual([
      "running",
      started,
    ]);
  });

  it("leaves a record newer than the run as it is: the stream may still replay old runs", () => {
    const later = "2026-01-01T00:05:00Z";
    for (const status of ["completed", "running"] as const)
      expect(
        kept(run("failed"), { run_status: status, last_activity_at: later }),
      ).toEqual([status, later]);
    expect(kept({ ...emptyTranscript() }, { run_status: "idle" })).toEqual([
      "idle",
      conversation.last_activity_at,
    ]);
  });
});
