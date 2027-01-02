import {
  QueryClient,
  QueryClientProvider,
  useQuery,
} from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import core from "../i18n/generated/en.core.json";
import type { Conversation } from "../protocol/generated/api";
import { ready } from "../test/frames";
import { helperId, leadId, teamId } from "../test/teams";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";
import { LiveConversation } from "../transcript/LiveConversation";

vi.mock("./requests", async (importOriginal) => {
  const actual = await importOriginal<typeof import("./requests")>();
  return {
    readTeam: vi.fn(actual.readTeam),
    readTeamMessages: vi.fn(actual.readTeamMessages),
    answerTeam: vi.fn(actual.answerTeam),
    stopTeam: vi.fn(actual.stopTeam),
  };
});
vi.mock("../transcript/use-held", async (importOriginal) => ({
  gatewayTurn: (await importOriginal<typeof import("../transcript/use-held")>())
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
      features: { agent_teams: true },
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

const record = (extra: Partial<Conversation>): Conversation => ({
  id: leadId,
  owner_id: "0195d8c0-0000-7000-8000-000000000009",
  title: "Lead a team of three helpers",
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "person",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  last_activity_at: "2026-01-01T00:00:00Z",
  workspace_id: leadId,
  mcp_servers: [],
  connectors: [],
  run_status: "idle",
  team: null,
  ...extra,
});
// A helper of the lead's on its files: its own record, as its page gets it.
const helperRecord = (
  team: Partial<NonNullable<Conversation["team"]>>,
): Conversation =>
  record({
    id: helperId(3),
    title: "helper-c",
    workspace_id: leadId,
    team: {
      role: "member",
      round: 1,
      id: teamId,
      state: "running",
      lead: { id: leadId, title: "Lead a team of three helpers" },
      name: "helper-c",
      helper_state: "queued",
      ...team,
    },
  });

/** The task's page as it reads its own record again. */
function Page({ first }: { first: Conversation }) {
  const { data } = useQuery({
    queryKey: ["conversation", first.id],
    queryFn: () => api.conversation(first.id),
    initialData: first,
    staleTime: Infinity,
  });
  return <LiveConversation conversation={data} />;
}

async function show(conversation: Conversation, frames: unknown[]) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache, []);
  cache.setQueryData(["models"], { items: [] });
  cache.setQueryData(["conversation", conversation.id], conversation);
  render(<Page first={conversation} />, {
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
  vi.stubGlobal("EventSource", Stream);
  Stream.opened = [];
});
afterEach(() => vi.unstubAllGlobals());

const mine = { ...ready, conversation_id: helperId(3) };
const own = { name: "redis-dev", workspace: "own_copy" as const };
const line = async (words: string | RegExp) =>
  waitFor(() => expect(screen.getByText(words)).toBeVisible());
const word = (name: string) =>
  expect(screen.getAllByText(name).length).toBeGreaterThan(0);

// Found on 1 Jan 2027 on a person's pictures of three helpers that had never worked: each page read like a new task's, Ready,
// with "Send a message to begin."
// WEB-U-014: every task page loads the core words; a helper's first ones are needed on a helper's page alone.
it("WEB-U-969 keeps its words out of what every task page loads", () => {
  const keys = Object.keys(core.messages);
  expect(keys.filter((key) => key.startsWith("team.start"))).toEqual([]);
});

describe("WEB-U-969 a helper that hasn't worked yet says what became of it", () => {
  afterEach(() => {
    expect(screen.queryByText(/Send a message to begin/)).toBeNull();
    expect(screen.queryByText("Ready")).toBeNull();
  });

  it("is getting its copy: it says so, and that it starts by itself", async () => {
    await show(
      helperRecord({ ...own, helper_state: "working", start: "copying" }),
      [mine],
    );
    await line(/is getting its own copy of the lead's files/);
    word("Copying files…");
    expect(
      screen.getByText(/You can write once its copy is there/),
    ).toBeVisible();
  });

  it("is about to start: a message can be written", async () => {
    await show(
      helperRecord({ ...own, helper_state: "working", start: "starting" }),
      [mine],
    );
    await line(/is about to start, with its brief from the lead first/);
    expect(screen.queryByText(/write to the lead/)).toBeNull();
  });

  it.each([
    [
      "copy_failed",
      /its copy of the lead's files couldn't be made.*start it again/,
    ],
    ["copy_too_large", /too large for a copy.*on the lead's own files/],
    ["copy_restart", /the server restarted while.*start it again/],
    ["no_brief", /within 10 minutes.*start it again/],
  ] as const)(
    "couldn't start (%s): why, and what helps",
    async (start, words) => {
      await show(helperRecord({ ...own, helper_state: "failed", start }), [
        mine,
      ]);
      await line(words);
      word("Couldn't start");
      expect(
        screen.getByText(/can't start any more: write to the lead/),
      ).toBeVisible();
    },
  );

  it("lost its environment before its first turn: a message helps, so its box stays", async () => {
    await show(helperRecord({ ...own, helper_state: "failed" }), [mine]);
    await line(/environment didn't start. Send it a message to try again/);
    word("Couldn't start");
    expect(screen.queryByText(/can't start any more/)).toBeNull();
  });

  // Found by a review on 2 Jan 2027: after its team's end nobody sends a brief any more, and the page still promised one.
  it.each([
    { why: "it never got its brief", start: "no_brief" as const },
    { why: "it lost its environment", start: undefined },
  ])(
    "never started ($why), and its team has ended: a message starts it as an ordinary task",
    async ({ start }) => {
      await show(
        helperRecord({
          ...own,
          state: "ended",
          helper_state: "failed",
          ...(start ? { start } : {}),
        }),
        [mine],
      );
      await line(/never started, and its team has ended.*without its brief/);
      word("Couldn't start");
      expect(
        screen.queryByText(/gets its brief from the lead first/),
      ).toBeNull();
      expect(screen.queryByText(/can't start any more/)).toBeNull();
    },
  );

  it("has no files after its team's end either: nothing can be sent", async () => {
    await show(
      helperRecord({
        ...own,
        state: "ended",
        helper_state: "failed",
        start: "copy_failed",
      }),
      [mine],
    );
    await line(/its copy of the lead's files couldn't be made/);
    expect(
      screen.getByText(/can't start any more: write to the lead/),
    ).toBeVisible();
  });

  it("was stopped alone while its team goes on: nothing is said of the team", async () => {
    await show(
      helperRecord({
        name: "backend",
        workspace: "my_files",
        helper_state: "stopped",
      }),
      [mine],
    );
    await line(
      "This helper was stopped before it started. It made no changes.",
    );
  });
});

describe("WEB-U-970 a helper's page goes on by itself from its copy to its start", () => {
  afterEach(() => vi.useRealTimers());
  it("says that its copy failed without a reload, and then reads no more", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const read = vi
      .spyOn(api, "conversation")
      .mockResolvedValue(
        helperRecord({ ...own, helper_state: "failed", start: "copy_failed" }),
      );
    await show(
      helperRecord({ ...own, helper_state: "working", start: "copying" }),
      [mine],
    );
    await line(/is getting its own copy/);
    await act(() => vi.advanceTimersByTimeAsync(5_500));
    await line(/couldn't be made/);
    const asked = read.mock.calls.length;
    expect(asked).toBeGreaterThan(0);
    await act(() => vi.advanceTimersByTimeAsync(30_000));
    expect(read.mock.calls.length).toBe(asked);
    read.mockRestore();
  });

  // Found by the same review: on a computer busy with that copy an answer may take longer than the next look.
  it("waits for a slow answer instead of asking anew over it", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    const read = vi.spyOn(api, "conversation").mockImplementation(
      () =>
        new Promise((resolve) => {
          setTimeout(
            () =>
              resolve(
                helperRecord({
                  ...own,
                  helper_state: "failed",
                  start: "copy_failed",
                }),
              ),
            12_000,
          );
        }),
    );
    await show(
      helperRecord({ ...own, helper_state: "working", start: "copying" }),
      [mine],
    );
    await line(/is getting its own copy/);
    await act(() => vi.advanceTimersByTimeAsync(18_000));
    await line(/couldn't be made/);
    expect(read.mock.calls.length).toBe(1);
    read.mockRestore();
  });
});
