import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import type {
  Conversation,
  QueuedMessage,
  QueuedMessages,
} from "../protocol/generated/api";
import type { ServerFrame } from "../protocol/generated/protocol";
import { conversationId, frame } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { unanswered } from "./unanswered";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
const COLLEAGUE = "0195d8c0-0000-7000-8000-0000000000a2";
let reader = ME;
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: reader,
      email: "me@example.invalid",
      limits: { upload_bytes: 1024 },
      features: { agent_teams: false },
    },
  }),
}));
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
  last_activity_at: "2026-01-01T00:00:00Z",
  run_status: "completed",
  workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
  mcp_servers: [],
  connectors: [],
  team: null,
} as Conversation;
const TEXT = "Go on, please.";
const mine: QueuedMessage = {
  id: "7",
  text: TEXT,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-01-01T00:00:01Z",
  state: "waiting_for_slot",
};
/** Handed to an environment, and no run took it yet. */
const untaken: QueuedMessage = {
  ...mine,
  state: "sent",
  sent_at: "2026-01-01T00:00:02Z",
  taken: false,
};
const theirs: QueuedMessage = {
  ...mine,
  id: "6",
  text: "A colleague's words.",
  author: { id: COLLEAGUE, email: "colleague@example.invalid" },
};
const earlier = [
  frame(1, { type: "message.user", text: "Start, please.", attachments: [] }),
  frame(2, { type: "run.started", run_id: "r-1" }),
];
const done = frame(3, { type: "run.completed", run_id: "r-1" });

/** The same from an older gateway, which doesn't say whether a run took it. */
const older = (message: QueuedMessage) => {
  const said = { ...message };
  delete said.taken;
  return said;
};

/** How the gateway's list behaves: today's, an older gateway's without `taken` and `seq`, or one that can't be read. */
type Lists = "today" | "older" | "fails";

/** A page on a task and the gateway behind it. */
async function open({
  first = false,
  lists = "today" as Lists,
  before = [] as ServerFrame[],
}) {
  let transcript: Transcript = before.reduce(apply, emptyTranscript());
  let list: QueuedMessages = { items: [], seq: before.length };
  let reply: ((held: boolean) => void) | null = null;
  vi.spyOn(api, "queuedMessages").mockImplementation(() =>
    lists === "fails"
      ? Promise.reject(new ApiError(403, "forbidden", "No."))
      : Promise.resolve(list),
  );
  const sends = vi.spyOn(api, "message").mockReturnValue({
    execute: () =>
      new Promise((answer) => {
        reply = (held) =>
          answer({
            accepted: true,
            conversation_id: conversationId,
            message_id: mine.id,
            held,
            executionStatus: "completed",
          });
      }),
  } as unknown as ReturnType<typeof api.message>);
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  const page = () => (
    <QueryClientProvider client={cache}>
      <LiveConversation
        conversation={conversation}
        initialMessage={first ? { id: mine.id, text: TEXT } : null}
      />
    </QueryClientProvider>
  );
  const show = () =>
    vi
      .mocked(useTranscript)
      .mockReturnValue({ transcript, connection: "live" });
  show();
  const view = render(page());
  await settle();
  const frames = async (...next: ServerFrame[]) => {
    transcript = next.reduce(apply, transcript);
    show();
    act(() => view.rerender(page()));
    await settle();
  };
  return {
    frames,
    press: async () => {
      const box = screen.getByRole("textbox", { name: "Message" });
      fireEvent.change(box, { target: { value: TEXT } });
      fireEvent.keyDown(box, { key: "Enter" });
      await settle();
      expect(sends, "it was sent").toHaveBeenCalledTimes(1);
    },
    replies: async (held = false) => {
      act(() => reply?.(held));
      await settle();
    },
    /** What the gateway's list says from now on; told, the page asks for it at once. */
    has: async (items: QueuedMessage[], seq: number, told = true) => {
      list = lists === "older" ? { items: items.map(older) } : { items, seq };
      if (told) await frames({ type: "message.queue", held: [], dropped: [] });
    },
    environment: (
      state: "queued" | "creating" | "ready" | "destroyed",
      recovery?: { losses: number; retry_in_secs?: number },
    ) =>
      frames({
        type: "session.ready",
        conversation_id: conversationId,
        resumed: false,
        sandbox: { backend: "docker", state, ...(recovery && { recovery }) },
      }),
    /** A run takes it, as the journal's event `seq`. */
    taken: (seq: number) =>
      frames(
        frame(seq, { type: "message.user", text: TEXT, attachments: [] }),
        frame(seq + 1, { type: "run.started", run_id: "r-2" }),
      ),
  };
}

const settle = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(30);
  });
const stands = (text = TEXT) =>
  screen.queryAllByText(text, { ignore: "textarea" }).length;
/** From its first showing on: how often it stood on the page, at every change of the page when that wasn't once. */
function looks() {
  const wrong: number[] = [];
  let shown = false;
  const look = () => {
    const now = stands();
    shown ||= now > 0;
    if (shown && now !== 1) wrong.push(now);
  };
  look();
  const watch = new MutationObserver(look);
  watch.observe(document.body, {
    childList: true,
    subtree: true,
    characterData: true,
  });
  return () => {
    expect(shown, "it was on the page at all").toBe(true);
    expect(wrong, "times on the page, when not once").toEqual([]);
    expect(stands()).toBe(1);
  };
}

beforeEach(() => {
  reader = ME;
  vi.useFakeTimers();
  unanswered.clear();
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

// TEST: WEB-U-833
// Found on 27 December 2026 on the real stack: the page hid its own copy of a message only while the environment was made.
// Up, with no run that had taken the message yet, the gateway's list still had it, and it stood on the page twice.
describe("WEB-U-833 a message stands on the page exactly once", () => {
  it.each<Lists>(["today", "older", "fails"])(
    "a new task's first message, until its run goes (the list: %s)",
    async (lists) => {
      const task = await open({ first: true, lists });
      const once = looks();
      await task.has([mine], 0);
      await task.environment("queued");
      await task.environment("creating");
      await task.environment("ready");
      await task.has([untaken], 0);
      await task.taken(1);
      await task.has([], 1);
      once();
    },
  );

  it.each<Lists>(["today", "older", "fails"])(
    "one to a task whose environment sleeps (the list: %s)",
    async (lists) => {
      const task = await open({ lists, before: [...earlier, done] });
      const once = looks();
      await task.press();
      await task.replies();
      await task.has([mine], 3, false);
      await task.environment("creating");
      await task.has([mine], 3);
      await task.environment("ready");
      await task.has([untaken], 3);
      await task.taken(4);
      await task.has([], 4);
      once();
    },
  );

  it("one the list names before the send is answered", async () => {
    const task = await open({ before: [...earlier, done] });
    const once = looks();
    await task.press();
    await task.has([mine], 3);
    await task.environment("creating");
    await task.environment("ready");
    await task.has([untaken], 3);
    await task.replies();
    await task.taken(4);
    once();
  });

  it("one's own while only a colleague's waits in the list", async () => {
    const task = await open({ before: [...earlier, done] });
    const once = looks();
    await task.press();
    await task.has([theirs], 3);
    await task.replies();
    await task.environment("queued");
    await task.environment("creating");
    expect(stands(theirs.text)).toBe(1);
    await task.has([theirs, mine], 3);
    expect(stands(theirs.text)).toBe(1);
    once();
  });

  it("one's own when a colleague takes theirs back", async () => {
    const task = await open({ before: [...earlier, done] });
    const once = looks();
    await task.press();
    await task.replies();
    await task.environment("creating");
    await task.has([theirs], 3);
    await task.has([], 3);
    await task.has([mine], 3);
    once();
  });

  it("the same words as one that waits already are another message", async () => {
    const task = await open({ before: [...earlier, done] });
    await task.has([{ ...untaken, id: "5" }], 3);
    await task.press();
    expect(stands()).toBe(2);
    await task.replies();
    expect(stands()).toBe(2);
    await task.has([{ ...untaken, id: "5" }, untaken], 3);
    expect(stands()).toBe(2);
  });

  it("one after a lost environment, put back and handed over again", async () => {
    const task = await open({ before: [...earlier, done] });
    const once = looks();
    await task.press();
    await task.replies();
    await task.environment("creating");
    await task.has([mine], 3);
    await task.environment("ready");
    await task.has([untaken], 3);
    await task.environment("destroyed", { losses: 1, retry_in_secs: 5 });
    await task.has([{ ...mine, state: "held" }], 3);
    await task.environment("creating", { losses: 1 });
    await task.environment("ready");
    await task.has([untaken], 3);
    await task.taken(4);
    once();
  });

  it.each([true, false])(
    "one held behind a run (the list first: %s)",
    async (listFirst) => {
      const task = await open({ before: earlier });
      const once = looks();
      const held: QueuedMessage = { ...mine, state: "held" };
      await task.press();
      await task.has([held], 2, listFirst);
      await task.replies(true);
      await task.has([held], 2);
      await task.frames(done);
      await task.has([untaken], 3);
      await task.taken(4);
      await task.has([], 4);
      once();
    },
  );

  it.each([
    ["a second tab", ME],
    ["a colleague's", COLLEAGUE],
  ])("in %s", async (_, who) => {
    reader = who;
    const task = await open({ before: [...earlier, done] });
    const once = looks();
    await task.environment("creating");
    await task.has([mine], 3);
    await task.environment("ready");
    await task.has([untaken], 3);
    await task.taken(4);
    await task.has([], 4);
    once();
  });
});
