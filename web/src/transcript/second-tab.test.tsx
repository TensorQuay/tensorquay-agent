import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type {
  Conversation,
  QueuedMessage,
  QueuedMessages,
} from "../protocol/generated/api";
import type { ServerFrame } from "../protocol/generated/protocol";
import { conversationId, frame } from "../test/frames";
import { Source } from "../test/stream-store";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { REPLAY_HOLD_MAX_MS } from "./store";

const sources: Source[] = [];
vi.mock("../api/stream", () => ({
  openEventStream: () => {
    const source = new Source();
    sources.push(source);
    return source;
  },
}));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
      limits: { upload_bytes: 1024 },
      features: { agent_teams: false },
    },
  }),
}));
/** The task's earlier run is done, so the page holds its history back until all of it is there (WEB-U-580). */
const conversation = {
  id: conversationId,
  owner_id: ME,
  title: "Workspace review",
  model_route: "local",
  template: "workstation",
  pinned: false,
  title_source: "message",
  backend: "docker",
  state: "active",
  created_at: "2026-01-01T00:00:00Z",
  updated_at: "2026-01-01T00:00:00Z",
  // The end of that run: what starts after it is new.
  last_activity_at: "2026-01-01T00:00:00.300Z",
  run_status: "completed",
  workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
  mcp_servers: [],
  connectors: [],
  team: null,
} as Conversation;
const TEXT = "Go on, please.";
const message: QueuedMessage = {
  id: "7",
  text: TEXT,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-01-01T00:00:11Z",
  state: "held",
};
/** Handed to the environment that has just come up, and no run took it. */
const handedOver: QueuedMessage = {
  ...message,
  state: "sent",
  sent_at: "2026-01-01T00:00:12Z",
  taken: false,
};
/** The gateway's answer takes this long to reach the page. */
const LATE = 200;
const EVERY = 20;

const session = (
  state: "creating" | "ready" | "busy",
  resumed = false,
): ServerFrame => ({
  type: "session.ready",
  conversation_id: conversationId,
  resumed,
  sandbox: { backend: "docker", state },
});
const earlier = [
  frame(1, { type: "message.user", text: "Start, please.", attachments: [] }),
  frame(2, { type: "run.started", run_id: "run-example" }),
  frame(3, { type: "run.completed", run_id: "run-example" }),
];

/** A tab opened on the task; the gateway's list of its messages is `first` until it is told otherwise. */
function tab(
  first: QueuedMessage,
  run_status: "completed" | "running" = "completed",
) {
  let list: QueuedMessages = { items: [first], seq: 3 };
  const reads = vi.spyOn(api, "queuedMessages").mockImplementation(async () => {
    const answer = list;
    await new Promise((done) => setTimeout(done, LATE));
    return answer;
  });
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  render(
    <QueryClientProvider client={cache}>
      <LiveConversation conversation={{ ...conversation, run_status }} />
    </QueryClientProvider>,
  );
  const seen: string[] = [];
  const header = () =>
    screen.getByRole("group", { name: "Run status" }).textContent ?? "";
  return {
    reads,
    seen,
    header,
    has: (item: QueuedMessage) => {
      list = { items: [item], seq: 3 };
    },
    stream: (...frames: ServerFrame[]) => {
      act(() => {
        const source = sources.at(-1);
        if (!source) throw new Error("No stream was opened");
        if (frames.length === 0) source.dispatchEvent(new Event("open"));
        for (const one of frames) source.send(one);
      });
    },
    /** Looks at the page every 20 ms, and notes each look that says something else than the one before. */
    looks: async (ms: number) => {
      for (let at = 0; at < ms; at += EVERY) {
        await act(() => vi.advanceTimersByTimeAsync(EVERY));
        const now = `${screen.queryAllByText(TEXT).length} times, "${header()}"`;
        if (seen.at(-1) !== now) seen.push(now);
      }
    },
  };
}
const block = () =>
  screen.queryByRole("group", { name: /^Waiting to send/ }) ??
  screen.queryByText(/^Waiting to send/);

beforeEach(() => {
  sources.length = 0;
  vi.useFakeTimers();
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

// TEST: WEB-U-878
// Found on 29 Dec 2026: a second tab, opened while the task's environment started again, said "Starting…", "Done" for as
// long as one read of the list took, and "Starting…" again. Its first list had the message as held (put back between two
// environments); the next environment was up before the tab's long history was in.
describe("WEB-U-878 a second tab, opened while a message waits for the next environment", () => {
  it.each([
    ["put back, and handed over while the history loads", message],
    ["handed over already", handedOver],
  ])(
    "says Starting… all the time, the message there once: %s",
    async (_, first) => {
      const { stream, looks, has, seen, reads } = tab(first);
      stream();
      stream(session("creating"));
      await looks(LATE + 100);
      // From here on every look counts: the list was read, and says that the message waits.
      expect(reads).toHaveBeenCalled();
      expect(seen.at(-1)).toMatch(/^1 times, "Starting…/);
      seen.splice(0, seen.length - 1);
      stream(...earlier);
      await looks(100);
      has(handedOver);
      stream(session("ready", true));
      await looks(2 * LATE + 100);
      expect(seen).toEqual([seen[0]]);
    },
  );

  // A history that takes longer than the page holds it back shows as it comes, and its old runs pass by as if they went on.
  it("stays at the talk's end while a slow history's old run passes by", async () => {
    vi.spyOn(api, "conversation").mockResolvedValue(conversation);
    const { stream, looks, seen } = tab(message);
    stream();
    stream(session("creating"));
    await looks(LATE + 100);
    expect(block()).toBeNull();
    seen.splice(0, seen.length - 1);
    // Its run has begun and not ended when the hold is over; a frame a second says that the history still comes.
    stream(...earlier.slice(0, 2));
    for (let seq = 3; seq * 1000 <= REPLAY_HOLD_MAX_MS + 3000; seq++) {
      stream(frame(seq, { type: "text.delta", text: "One more line. " }));
      await looks(1000);
    }
    expect(screen.getByText("Start, please.")).toBeVisible();
    expect(block()).toBeNull();
    expect(seen).toEqual([seen[0]]);
  });

  it("leaves one held behind a run that goes on over the box, under Working…", async () => {
    const { stream, looks, seen } = tab(message, "running");
    stream();
    stream(session("busy"));
    await looks(LATE + 100);
    seen.splice(0, seen.length - 1);
    expect(block()).not.toBeNull();
    stream(
      ...earlier,
      frame(4, { type: "message.user", text: "And now?", attachments: [] }),
      frame(5, { type: "run.started", run_id: "run-two" }),
      session("busy", true),
    );
    await looks(2 * LATE + 100);
    expect(block()).not.toBeNull();
    expect(seen.filter((look) => !/^1 times, "Working…/.test(look))).toEqual(
      [],
    );
  });
});
