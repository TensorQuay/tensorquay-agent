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

// WEB-U-830, WEB-U-831 (found on 27 December 2026 on the real stack): a task with a long history was opened and written to
// at once. The page counted the person's turns to know when a run took the message, and the history raised that count as it
// came: the message went from the page until the page next read the gateway's list, which keeps every message.
vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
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
/** Where the task's journal stood as the page opened. */
const HEAD = 900;
const mine: QueuedMessage = {
  id: "7",
  text: TEXT,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-01-01T00:00:01Z",
  state: "waiting_for_slot",
};
const said = (seq: number, text: string, brief = false) =>
  frame(seq, {
    type: "message.user",
    text,
    attachments: [],
    ...(brief && {
      lead_brief: {
        role: "reviewer",
        workspace: "own_copy",
        brief: { objective: "Look.", output: "A list.", boundaries: "None." },
      },
    }),
  });
const old = [said(1, "The first question."), said(400, "The second question.")];

type Answer = "accepted" | Error;
/** Why the gateway keeps a message as not sent: no other reason, and no other code, comes for one it accepted. */
type Unstarted =
  "sandbox_failed" | "runtime_start_failed" | "decision_engine_unavailable";

/** A page on a task whose history loads, the gateway behind it, and one message sent before any of that history came. */
async function sentWhileItLoads({
  knows = true,
  lists = true,
  answer = "accepted" as Answer,
}) {
  let transcript: Transcript = emptyTranscript();
  let opening: Transcript | undefined = knows
    ? { ...emptyTranscript(), sandbox: "ready", lastSeq: HEAD }
    : undefined;
  let list: QueuedMessages = { items: [], seq: HEAD };
  let reply: (() => void) | null = null;
  const reads = vi
    .spyOn(api, "queuedMessages")
    // Nothing known yet: the page's first question about its messages is still on its way.
    .mockImplementation((_id, signal) => {
      if (!lists) return Promise.reject(new ApiError(403, "forbidden", "No."));
      return !knows && reads.mock.calls.length === 1
        ? new Promise((_, reject) => {
            signal?.addEventListener("abort", () => reject(new Error("left")));
          })
        : Promise.resolve(list);
    });
  vi.spyOn(api, "message").mockReturnValue({
    execute: () =>
      new Promise((done, refuse) => {
        reply = () => {
          if (answer !== "accepted") refuse(answer);
          else
            done({
              accepted: true,
              conversation_id: conversationId,
              message_id: "7",
              held: false,
              executionStatus: "completed",
            });
        };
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
      <LiveConversation conversation={conversation} />
    </QueryClientProvider>
  );
  const show = () =>
    vi.mocked(useTranscript).mockReturnValue({
      transcript,
      connection: "live",
      ...(opening && { opening }),
    });
  show();
  const view = render(page());
  await settle();
  fireEvent.change(box(), { target: { value: TEXT } });
  fireEvent.keyDown(box(), { key: "Enter" });
  await settle();
  const frames = async (...next: ServerFrame[]) => {
    for (const one of next) {
      // The events between two of these are left out here.
      if (one.type === "event")
        transcript = { ...transcript, lastSeq: one.seq - 1 };
      transcript = apply(transcript, one);
    }
    show();
    act(() => view.rerender(page()));
    await settle();
  };
  const environment = (state: "creating" | "ready" | "failed") =>
    frames({
      type: "session.ready",
      conversation_id: conversationId,
      resumed: false,
      sandbox: { backend: "docker", state },
    });
  return {
    frames,
    /** The gateway answers the message. */
    replies: async () => {
      act(() => reply?.());
      await settle();
    },
    /** The history is in: from now on the transcript is the task. */
    loaded: async () => {
      opening = undefined;
      transcript = {
        ...transcript,
        lastSeq: Math.max(HEAD, transcript.lastSeq),
      };
      await frames();
    },
    /** What the gateway has from now on, for the page's next question. */
    stores: (items: QueuedMessage[], seq: number) => {
      list = { items, seq };
    },
    has: async (items: QueuedMessage[], seq?: number) => {
      list = seq === undefined ? { items } : { items, seq };
      await frames({ type: "message.queue", held: [], dropped: [] });
    },
    environment,
    /** Its environment doesn't start, for good, as the gateway tells it: the list has it, then the reason, then the list's news. */
    unstarted: async (code: Unstarted, seq = HEAD) => {
      list = { items: [{ ...mine, state: "dropped", reason: code }], seq };
      await frames({
        type: "error",
        code,
        message: "The environment stopped before it was ready.",
        retryable: true,
      });
      await environment("failed");
      await frames({ type: "message.queue", held: [], dropped: [mine.id] });
    },
    /** The list can be read from now on. */
    readable: () => {
      lists = true;
    },
  };
}

const settle = () =>
  act(async () => {
    await vi.advanceTimersByTimeAsync(30);
  });
const box = () =>
  screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
/** How often the message stands in the talk. */
const stands = () => screen.queryAllByText(TEXT, { ignore: "textarea" }).length;
/** From its first showing on: how often the page was without the message, at any change of it. */
function gaps() {
  let gone = 0;
  const watch = new MutationObserver(() => {
    if (!stands()) gone += 1;
  });
  watch.observe(document.body, {
    childList: true,
    subtree: true,
    characterData: true,
  });
  return () => gone;
}

beforeEach(() => {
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

describe("WEB-U-830 a message sent while the history loads stays on the page until a run took it", () => {
  it.each([true, false])(
    "at every change of the page, once, until its own turn has come (the task's state known: %s)",
    async (knows) => {
      const task = await sentWhileItLoads({ knows });
      expect(stands()).toBe(1);
      const gone = gaps();
      await task.frames(old[0]!);
      await task.replies();
      expect(stands()).toBe(1);
      await task.frames(old[1]!);
      await task.has([mine], HEAD);
      await task.loaded();
      await task.environment("creating");
      expect(stands()).toBe(1);
      await task.environment("ready");
      await task.has([{ ...mine, state: "sent", taken: false }], HEAD);
      expect(stands()).toBe(1);
      await task.has([], HEAD + 1);
      await task.frames(said(HEAD + 1, TEXT));
      expect(stands()).toBe(1);
      expect(screen.queryByText("Sending…")).toBeNull();
      await task.frames(
        frame(HEAD + 2, { type: "run.started", run_id: "r-901" }),
      );
      expect(stands()).toBe(1);
      expect(box()).toBeEnabled();
      expect(gone()).toBe(0);
    },
  );

  it("is taken at once by a run that began before the page knew anything", async () => {
    const task = await sentWhileItLoads({ knows: false });
    await task.has([], HEAD + 1);
    await task.replies();
    await task.frames(...old);
    expect(stands()).toBe(1);
    await task.frames(said(HEAD + 1, TEXT));
    expect(stands()).toBe(1);
    expect(screen.queryByText("Sending…")).toBeNull();
  });

  it("isn't taken by a list that was read before it was sent", async () => {
    const task = await sentWhileItLoads({ knows: false });
    await task.has([], HEAD);
    await task.frames(...old);
    await task.loaded();
    expect(stands()).toBe(1);
    task.stores([mine], HEAD);
    await task.replies();
    expect(stands()).toBe(1);
  });

  it("goes by the stream's word alone where the list can't be read", async () => {
    const task = await sentWhileItLoads({ lists: false });
    await task.replies();
    await task.frames(...old);
    await task.loaded();
    expect(stands()).toBe(1);
    expect(screen.getAllByText("Sending…")).not.toHaveLength(0);
    await task.frames(said(HEAD + 1, TEXT));
    expect(stands()).toBe(1);
    expect(screen.queryByText("Sending…")).toBeNull();
  });

  it.each([
    ["the list can't be read", { lists: false }],
    ["an older gateway's list doesn't say how far the journal goes", {}],
  ])("is taken by its turn when nothing was known and %s", async (_, how) => {
    const task = await sentWhileItLoads({ knows: false, ...how });
    await task.replies();
    expect(stands()).toBe(1);
    await task.has([]);
    await task.frames(said(1, TEXT));
    expect(stands()).toBe(1);
    expect(screen.queryByText("Sending…")).toBeNull();
  });

  it("isn't taken for an older turn with the same words, a helper's brief, or a colleague's turn", async () => {
    const task = await sentWhileItLoads({});
    await task.replies();
    await task.frames(said(1, "Look.", true), said(400, TEXT));
    expect(stands()).toBe(2);
    expect(screen.getAllByText("Sending…")).not.toHaveLength(0);
    await task.loaded();
    // A colleague's message went first; the list says how far the journal has come without this one.
    await task.has([mine], HEAD + 1);
    await task.frames(said(HEAD + 1, "A colleague's question."));
    expect(stands()).toBe(2);
    await task.has([], HEAD + 2);
    await task.frames(said(HEAD + 2, TEXT));
    expect(stands()).toBe(2);
    expect(screen.queryByText("Sending…")).toBeNull();
  });
});

describe("WEB-U-831 a message that fails while the history loads has one place, with a way to send it again", () => {
  it.each([
    ["429", new ApiError(429, "rate_limited", "No.")],
    ["503", new ApiError(503, "busy", "No.")],
    ["a cut line", new TypeError("Failed to fetch")],
  ])("refused with %s: back in the box", async (_, why) => {
    const task = await sentWhileItLoads({ answer: why });
    expect(box()).toHaveValue("");
    // Nobody can write in it while the message is on its way.
    expect(box().readOnly || box().disabled).toBe(true);
    await task.frames(old[0]!);
    await task.replies();
    expect(box()).toHaveValue(TEXT);
    expect(screen.getByRole("button", { name: "Retry message" })).toBeEnabled();
    fireEvent.change(box(), { target: { value: `${TEXT} Today.` } });
    await task.frames(old[1]!);
    await task.loaded();
    expect(box()).toHaveValue(`${TEXT} Today.`);
  });

  /** On its card, whole, once, and nowhere else. */
  function onItsCard() {
    expect(stands()).toBe(1);
    const card = screen
      .getAllByRole("article", { name: "Your message" })
      .find((one) => one.textContent.includes(TEXT));
    expect(card).toHaveTextContent("Not sent.");
    expect(screen.getAllByRole("button", { name: "Send again" })).toHaveLength(
      1,
    );
    expect(box()).toHaveValue("");
    expect(screen.queryByRole("button", { name: "Retry message" })).toBeNull();
  }

  it.each([
    ["sandbox_failed", "before the history is in"],
    ["sandbox_failed", "after it"],
    ["runtime_start_failed", "before the history is in"],
    ["decision_engine_unavailable", "before the history is in"],
  ] as const)(
    "accepted, and its environment didn't start (%s, %s): never off the page, then on its card",
    async (code, when) => {
      const task = await sentWhileItLoads({});
      const gone = gaps();
      await task.frames(old[0]!);
      await task.replies();
      task.stores([mine], HEAD);
      await task.environment("creating");
      if (when === "after it") {
        await task.frames(old[1]!);
        await task.loaded();
      }
      await task.unstarted(code);
      onItsCard();
      if (when !== "after it") {
        await task.frames(old[1]!);
        await task.loaded();
      }
      onItsCard();
      expect(gone()).toBe(0);
    },
  );

  it("stays on the page through a start that had begun before it was sent, which gives no cause to read the list", async () => {
    const task = await sentWhileItLoads({});
    const gone = gaps();
    await task.environment("creating");
    await task.replies();
    task.stores([mine], HEAD);
    await task.frames(...old);
    await task.loaded();
    expect(stands()).toBe(1);
    await task.unstarted("sandbox_failed");
    onItsCard();
    expect(gone()).toBe(0);
  });

  it.each([
    ["waits", mine],
    ["was handed over", { ...mine, state: "sent", taken: false } as const],
    ["was put back", { ...mine, state: "held" } as const],
  ])("not started after a colleague's turn, while it %s", async (_, listed) => {
    const task = await sentWhileItLoads({});
    await task.replies();
    await task.frames(old[0]!);
    await task.environment("creating");
    await task.has([listed], HEAD + 1);
    await task.frames(said(HEAD + 1, "A colleague's question."));
    expect(stands()).toBe(1);
    await task.unstarted("sandbox_failed", HEAD + 1);
    onItsCard();
  });

  it("is in the box while the list that has it can't be read, then on its card alone", async () => {
    const task = await sentWhileItLoads({ lists: false });
    await task.replies();
    await task.frames(old[0]!);
    await task.unstarted("sandbox_failed");
    expect(box()).toHaveValue(TEXT);
    await task.frames(old[1]!);
    await task.loaded();
    expect(box()).toHaveValue(TEXT);
    task.readable();
    await task.frames({ type: "message.queue", held: [], dropped: [mine.id] });
    onItsCard();
  });
});
