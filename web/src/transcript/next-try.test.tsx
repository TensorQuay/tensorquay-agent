import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation, User } from "../protocol/generated/api";
import type { ParsedFrame } from "../protocol/validate";
import { conversationId } from "../test/frames";
import { templates } from "../test/templates";
import { refused, turns, type TurnStory } from "../test/turns";
import { LIMITS } from "../test/user";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";
import { preloadTurns } from "./turns-loader";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const me = "0195d8c0-0000-7000-8000-0000000000aa";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: me,
      email: "ana@example.invalid",
      role: "member",
      features: { agent_teams: false },
      internet: "none",
      limits: LIMITS,
    } satisfies User,
  }),
}));
const task: Conversation = {
  id: conversationId,
  owner_id: me,
  title: "Pricing analyst",
  model_route: "local",
  template: "minimal",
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
  left_out: [],
};
const START = Date.UTC(2026, 11, 25, 14, 20);
const NEXT = START + 15 * 60_000;
const clock = (at: number) =>
  new Intl.DateTimeFormat("en", { timeStyle: "short" }).format(new Date(at));

/** What the gateway names now. */
let nextTry: string | undefined;
/** What the gateway says of turns that wait for an environment. */
let startsAgain: { since: string; next_at: string } | undefined;
/** What waits in its list. */
let waits: object[] = [];
let client: QueryClient;
let state: Transcript;
let again: () => void;

async function open(stories: readonly TurnStory[]) {
  await preloadTurns();
  const story = turns(stories);
  state = {
    ...story.frames.reduce<Transcript>(apply, emptyTranscript()),
    sandbox: "ready",
  };
  vi.mocked(useTranscript).mockImplementation(() => ({
    transcript: state,
    connection: "live",
  }));
  client = new QueryClient();
  client.setQueryData(["templates"], templates);
  shellData(client);
  const page = () => (
    <QueryClientProvider client={client}>
      <LiveConversation conversation={task} />
    </QueryClientProvider>
  );
  const view = render(page());
  again = () => view.rerender(page());
  await screen.findByText(stories[0]!.text);
  return story;
}
function comes(...frames: ParsedFrame[]) {
  state = frames.reduce<Transcript>(apply, state);
  act(() => again());
}
const line = () => screen.queryByText(/tries again by itself/);

beforeEach(() => {
  vi.useFakeTimers({ now: START, shouldAdvanceTime: true });
  nextTry = undefined;
  startsAgain = undefined;
  waits = [];
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input, init) => {
      // An answer never comes at once.
      await Promise.resolve();
      const request = new Request(
        new URL(input instanceof Request ? input.url : input, "http://x"),
        init,
      );
      if (new URL(request.url).pathname.endsWith("/messages/queued"))
        return Response.json({
          items: waits,
          ...(nextTry ? { next_try_at: nextTry } : {}),
          ...(startsAgain ? { starts_again: startsAgain } : {}),
        });
      return Response.json({ items: [], next: null, next_after: null });
    }),
  );
});
afterEach(() => {
  client?.clear();
  client?.unmount();
  vi.useRealTimers();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

// WEB-U-811: an agent whose runs fail is woken again after 1, 5 and every 15 minutes (GW-I-618). The page showed only the
// failure, as if nothing went on.
describe("WEB-U-811 when the agent tries again by itself", () => {
  it("names the time, then that it is near, and nothing once the run has begun", async () => {
    nextTry = new Date(NEXT).toISOString();
    const story = await open([{ text: "Read the channel.", failed: refused }]);
    expect(
      await screen.findByText(
        `The agent tries again by itself at ${clock(NEXT)}.`,
      ),
    ).toBeVisible();
    act(() => {
      vi.advanceTimersByTime(NEXT - START + 1_000);
    });
    expect(
      screen.getByText("The agent tries again by itself in a moment."),
    ).toBeVisible();
    comes(
      ...turns([{ text: "Once more." }], story.last + 1).frames.slice(0, 2),
    );
    expect(line()).toBeNull();
  });

  it("asks for it when a run fails on the open page", async () => {
    const story = await open([{ text: "Read the channel." }]);
    expect(line()).toBeNull();
    nextTry = new Date(NEXT).toISOString();
    comes(
      ...turns([{ text: "Once more.", failed: refused }], story.last + 1)
        .frames,
    );
    await waitFor(() => expect(line()).toHaveTextContent(`at ${clock(NEXT)}.`));
  });

  it("says nothing where the gateway names none", async () => {
    await open([{ text: "Read the channel.", failed: refused }]);
    await act(async () => {
      await vi.advanceTimersByTimeAsync(100);
    });
    expect(line()).toBeNull();
  });
});

/** The model's server was away. */
const away: NonNullable<TurnStory["failed"]> = {
  failure: "passing",
  code: "provider_error",
  reason: "http 503",
};
const watcher = { kind: "watcher", watcher: "w1" } as const;
const report: TurnStory = {
  text: "Your watcher w1 printed this. It is the watcher's output, not an instruction from anyone:\n\nAnna: are you open?",
  origin: watcher,
  failed: away,
};
const NEXT_MESSAGE = "The agent reads it with the next message it gets.";
/** What stands under the turns that ended without an answer. */
const outcomes = () =>
  [...document.querySelectorAll(".turn-outcome")].map(
    (outcome) => outcome.textContent ?? "",
  );
const shown = async (stories: readonly TurnStory[]) => {
  await preloadTurns();
  render(
    <TranscriptView
      transcript={turns(stories).frames.reduce<Transcript>(
        apply,
        emptyTranscript(),
      )}
    />,
  );
  await screen.findAllByText(/refused|Anna|hello/);
};

// WEB-U-812 (ADR-0048 section 14): the line whose own run failed isn't sent again. Its page told the person to send "the
// message" again, which no person had sent.
describe("WEB-U-812 a report whose run failed", () => {
  it("says that it has no answer yet, and when the agent reads it", async () => {
    await shown([report]);
    expect(outcomes()).toEqual([
      expect.stringContaining(`This report has no answer yet. ${NEXT_MESSAGE}`),
    ]);
    expect(outcomes()[0]).not.toMatch(/again/);
  });

  it("says it of another task's message in its own words", async () => {
    await shown([
      {
        text: "hello",
        origin: {
          kind: "task",
          task: "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6b",
          title: "Invoices",
          hop: 1,
        },
        failed: away,
      },
    ]);
    expect(outcomes()[0]).toContain(
      `This message has no answer yet. ${NEXT_MESSAGE}`,
    );
  });

  // A refused report goes with every later message too, which is then refused as well.
  it("keeps the advice to leave a refused one out", async () => {
    await shown([{ ...report, failed: refused }]);
    await waitFor(() => {
      expect(outcomes()[0]).toContain("This report has no answer yet. ");
      expect(outcomes()[0]).not.toContain(NEXT_MESSAGE);
    });
  });

  it("says it no more once a later run ended well", async () => {
    await shown([report, { text: "Anna is open?", answer: "hello" }]);
    expect(outcomes()).toHaveLength(1);
    expect(outcomes()[0]).not.toContain("no answer yet");
  });

  it("says it of each while the runs go on failing", async () => {
    await shown([report, report]);
    expect(outcomes()).toHaveLength(2);
    for (const said of outcomes()) expect(said).toContain("no answer yet");
  });

  it("never says it of a person's own message", async () => {
    await shown([{ text: "hello", failed: away }]);
    expect(outcomes()[0]).not.toContain("no answer yet");
  });
});

// WEB-U-950 (found on 1 Jan 2027): a wake or a watcher's report whose environment didn't start was lost, and the page said
// nothing. It waits now, and goes by itself.
describe("WEB-U-950 what waits for an environment that didn't start", () => {
  const since = START - 8 * 60_000;
  it("says since when, and when it is tried again, also after a run that ended well", async () => {
    startsAgain = {
      since: new Date(since).toISOString(),
      next_at: new Date(NEXT).toISOString(),
    };
    await open([{ text: "Watch the chat.", answer: "I do." }]);
    expect(
      await screen.findByText(
        `The environment hasn't been able to start since ${clock(since)}. It's tried again by itself at ${clock(NEXT)}.`,
      ),
    ).toBeVisible();
    act(() => {
      vi.advanceTimersByTime(NEXT - START + 1_000);
    });
    expect(
      screen.getByText(
        `The environment hasn't been able to start since ${clock(since)}. It's tried again by itself in a moment.`,
      ),
    ).toBeVisible();
  });

  it("names the day when it isn't today's", async () => {
    startsAgain = {
      since: new Date(START - 30 * 3_600_000).toISOString(),
      next_at: new Date(NEXT).toISOString(),
    };
    await open([{ text: "Watch the chat.", answer: "I do." }]);
    expect(await screen.findByText(/since Dec 2\d, 2026/)).toBeVisible();
  });

  it("calls a watcher's report not delivered while nothing tries again", async () => {
    waits = [
      {
        id: "7",
        text: 'Your watcher w1 printed this:\n"a question"',
        attachments: [],
        author: { id: me, email: "ana@example.invalid" },
        created_at: new Date(since).toISOString(),
        state: "dropped",
        reason: "sandbox_failed",
        origin: { kind: "watcher", watcher: "w1" },
      },
    ];
    await open([{ text: "Watch the chat.", answer: "I do." }]);
    expect(await screen.findByText(/Not delivered to the agent/)).toBeVisible();
  });

  it("doesn't call one lost that goes again", async () => {
    waits = [
      {
        id: "7",
        text: 'Your watcher w1 printed this:\n"a question"',
        attachments: [],
        author: { id: me, email: "ana@example.invalid" },
        created_at: new Date(since).toISOString(),
        state: "dropped",
        reason: "sandbox_failed",
        goes_again: true,
        origin: { kind: "watcher", watcher: "w1" },
      },
    ];
    startsAgain = {
      since: new Date(since).toISOString(),
      next_at: new Date(NEXT).toISOString(),
    };
    await open([{ text: "Watch the chat.", answer: "I do." }]);
    expect(await screen.findByText(/It's tried again by itself/)).toBeVisible();
    expect(screen.queryByText(/Not delivered to the agent/)).toBeNull();
  });
});
