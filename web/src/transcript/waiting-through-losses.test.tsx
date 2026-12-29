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
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
const COLLEAGUE = "0195d8c0-0000-7000-8000-0000000000a2";
let reader = ME;
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: reader,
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
/** Handed to an environment, and no run took it. */
const untaken = {
  ...mine,
  state: "sent",
  sent_at: "2026-01-01T00:00:02Z",
  taken: false,
} as const;

/** The same, once the journal has it. */
const taken: QueuedMessage = { ...mine, state: "sent" };

/** The gateway's answer takes this long to reach the page. */
const LATE = 40;

/** A page on a task whose earlier run is done, and the gateway behind it. */
function task(own: boolean) {
  let transcript: Transcript = emptyTranscript();
  let list: QueuedMessages = { items: [], seq: 3 };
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
  const show = () =>
    vi
      .mocked(useTranscript)
      .mockReturnValue({ transcript, connection: "live" });
  const page = () => (
    <QueryClientProvider client={cache}>
      <LiveConversation
        conversation={conversation}
        initialMessage={own ? { id: mine.id, text: TEXT } : null}
      />
    </QueryClientProvider>
  );
  show();
  const view = render(page());
  const frames = (...next: ServerFrame[]) => {
    for (const one of next) transcript = apply(transcript, one);
    show();
    view.rerender(page());
  };
  const environment = (
    state: "queued" | "creating" | "ready" | "busy" | "destroyed" | "failed",
    recovery?: { losses: number; retry_in_secs?: number },
  ) =>
    frames({
      type: "session.ready",
      conversation_id: conversationId,
      resumed: false,
      sandbox: {
        backend: "docker",
        state,
        ...(recovery ? { recovery } : {}),
      },
    });
  return {
    reads,
    frames,
    environment,
    /** What the gateway has now; told, the page reads it again. */
    has: (items: QueuedMessage[], seq?: number, told = false) => {
      list = seq === undefined ? { items } : { items, seq };
      if (told) frames({ type: "message.queue", held: [], dropped: [] });
    },
  };
}

/** How often the message stands on the page, wherever: in the transcript, as waiting, or over the box. */
const stands = () => screen.queryAllByText(TEXT).length;
const header = () =>
  screen.getByRole("group", { name: "Run status" }).textContent ?? "";

beforeEach(() => {
  reader = ME;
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

const earlier = [
  frame(1, { type: "message.user", text: "Start, please.", attachments: [] }),
  frame(2, { type: "run.started", run_id: "run-example" }),
  frame(3, { type: "run.completed", run_id: "run-example" }),
];

// TEST: WEB-U-820
// Found on 26 Dec 2026: an environment that died while it loaded a task was started again and again, and the message it
// had been handed was off the page meanwhile, under "Done", for up to a minute.
describe("WEB-U-820 a message no run has taken yet stays on the page", () => {
  it.each([
    ["the tab that sent it", ME, true],
    ["another tab, or the phone", ME, false],
    ["a colleague who only reads", COLLEAGUE, false],
  ])("through three failing starts and a good one: %s", async (_, who, own) => {
    reader = who;
    const { frames, environment, has } = task(own);
    const seen: string[] = [];
    /** Looks at the page every 100 ms, and right after each change. */
    const looks = async (step: string, ms: number) => {
      for (let at = 0; at <= ms; at += 100) {
        if (at) await act(() => vi.advanceTimersByTimeAsync(100));
        const now = `${stands()} | ${header()}`;
        if (stands() !== 1 || /Done|Ready/.test(header()))
          seen.push(`${step}, ${at} ms: ${now}`);
      }
    };
    const then = (change: () => void) => {
      act(change);
    };

    then(() => frames(...earlier));
    has([mine], 3);
    then(() => environment("creating"));
    // Its first read of the list.
    await act(() => vi.advanceTimersByTimeAsync(100));
    await looks("the first start", 500);
    for (let loss = 1; loss <= 3; loss++) {
      then(() => environment("ready"));
      await looks(`${loss} is up, not handed over yet`, 100);
      then(() => has([untaken], 3, loss > 1));
      await looks(`${loss} loads`, 1500);
      const wait = [0, 5, 15][loss - 1]!;
      then(() =>
        environment("destroyed", { losses: loss, retry_in_secs: wait }),
      );
      await looks(`${loss} is lost`, wait * 1000 + 200);
      // Put back as the next one is made.
      then(() => {
        environment("creating", { losses: loss });
        has([{ ...mine, state: "held" }], 3, true);
      });
      await looks(`${loss} is replaced`, 500);
    }
    then(() => environment("ready"));
    then(() => has([untaken], 3, true));
    await looks("the fourth loads", 1500);
    // Read just before the journal has it, just after it, and before the page's stream does.
    then(() => has([taken], 4, true));
    await looks("the list is ahead of the page", 300);
    then(() =>
      frames(frame(4, { type: "message.user", text: TEXT, attachments: [] })),
    );
    await looks("the transcript has it", 300);
    then(() => frames(frame(5, { type: "run.started", run_id: "run-two" })));
    await looks("its run goes", 300);
    expect(seen).toEqual([]);
    expect(header()).toContain("Working");
  });

  const settle = () => act(() => vi.advanceTimersByTimeAsync(200));
  const block = () =>
    screen.queryByRole("group", { name: /^Waiting to send/ }) ??
    screen.queryByText(/^Waiting to send/);

  it("on a page opened in the middle of it, with no Cancel: it is on its way", async () => {
    const { frames, environment, has } = task(false);
    has([untaken], 3);
    act(() => {
      frames(...earlier);
      environment("destroyed", { losses: 3, retry_in_secs: 15 });
    });
    await settle();
    expect(stands()).toBe(1);
    expect(header()).toContain("Starting…");
    expect(header()).toContain("restarting in 15 s");
    expect(screen.queryByRole("button", { name: /Cancel/ })).toBeNull();
    // Before its next start it can't be taken back either.
    act(() => environment("creating", { losses: 3 }));
    await settle();
    expect(screen.queryByRole("button", { name: /Cancel/ })).toBeNull();
  });

  it("says why when it fails for good, with Send again, once", async () => {
    const { frames, environment, has } = task(false);
    has([untaken], 3);
    act(() => {
      frames(...earlier);
      environment("destroyed", { losses: 4, retry_in_secs: 45 });
    });
    await settle();
    act(() => {
      environment("failed", { losses: 5 });
      has([{ ...mine, state: "dropped", reason: "sandbox_failed" }], 3, true);
    });
    await settle();
    expect(stands()).toBe(1);
    expect(header()).toContain("Not sent.");
    expect(screen.getByRole("button", { name: "Send again" })).toBeVisible();
  });

  it("goes by the journal's order, not by the words: the same words as an earlier turn's", async () => {
    const { frames, environment, has } = task(false);
    act(() => {
      frames(...earlier);
      environment("ready");
      has([{ ...untaken, text: "Start, please." }], 3, true);
    });
    await settle();
    expect(screen.getAllByText("Start, please.")).toHaveLength(2);
    // A watcher's turn takes no person's message.
    act(() =>
      frames(
        frame(4, {
          type: "message.user",
          text: "The build ended.",
          attachments: [],
          origin: { kind: "watcher", watcher: "w-1" },
        }),
      ),
    );
    await settle();
    expect(screen.getAllByText("Start, please.")).toHaveLength(2);
    act(() =>
      frames(
        frame(5, {
          type: "message.user",
          text: "Start, please.",
          attachments: [],
        }),
      ),
    );
    expect(screen.getAllByText("Start, please.")).toHaveLength(2);
  });

  it("leaves one held behind a run over the box, at that run's end too", async () => {
    const { frames, environment, has } = task(false);
    act(() => {
      frames(...earlier.slice(0, 2));
      environment("busy");
      has([{ ...mine, state: "held" }], 2, true);
    });
    await settle();
    expect(block()).not.toBeNull();
    act(() => {
      frames(...earlier.slice(2));
      environment("ready");
    });
    await settle();
    expect(block()).not.toBeNull();
    expect(stands()).toBe(1);
    expect(
      screen.queryAllByRole("article", { name: "Your message" }),
    ).toHaveLength(1);
  });

  it("stands there on a page opened once the gateway has put it back", async () => {
    const { frames, environment, has } = task(false);
    act(() => {
      frames(...earlier);
      environment("destroyed", { losses: 2, retry_in_secs: 15 });
      has([{ ...mine, state: "held" }], 3, true);
    });
    await settle();
    expect(stands()).toBe(1);
    expect(block()).toBeNull();
    expect(header()).toContain("Starting…");
  });

  it("goes over the box when another message's run goes first", async () => {
    const { frames, environment, has } = task(false);
    act(() => {
      frames(...earlier);
      environment("ready");
      has([untaken], 3, true);
    });
    await settle();
    expect(block()).toBeNull();
    act(() => {
      frames(frame(4, { type: "run.started", run_id: "run-other" }));
      environment("busy");
      has([{ ...mine, state: "held" }], 4, true);
    });
    await settle();
    expect(stands()).toBe(1);
    expect(block()).not.toBeNull();
  });

  it("lists one just sent at once, while a long history still loads", async () => {
    const { frames, environment, has } = task(false);
    has([], 900);
    await settle();
    act(() => has([{ ...mine, state: "held" }], 901, true));
    // Before the stream has said a word, then with how the task stands, then with the first of its history.
    const listed = () => {
      expect(stands()).toBe(1);
      expect(block()).not.toBeNull();
    };
    await settle();
    listed();
    act(() => environment("busy"));
    await settle();
    listed();
    act(() => frames(...earlier.slice(0, 2)));
    await settle();
    listed();
  });

  // A gateway before this says neither how far the journal went nor that no run took a message.
  it("with an older gateway: while the task waits, as before, and not between two starts", async () => {
    const { frames, environment, has } = task(false);
    has([mine]);
    act(() => {
      frames(...earlier);
      environment("creating");
    });
    await settle();
    expect(stands()).toBe(1);
    expect(header()).toContain("Starting…");
    act(() => {
      environment("ready");
      has([], undefined, true);
    });
    await settle();
    expect(stands()).toBe(0);
    act(() => environment("destroyed", { losses: 1, retry_in_secs: 5 }));
    act(() => has([{ ...mine, state: "held" }], undefined, true));
    await settle();
    expect(stands()).toBe(1);
    expect(block()).not.toBeNull();
  });
});
