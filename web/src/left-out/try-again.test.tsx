import { readFileSync } from "node:fs";

import {
  QueryClient,
  QueryClientProvider,
  useQuery,
} from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { person, task } from "../test/going-back";
import { templates } from "../test/templates";
import { refused, turns, type TurnStory } from "../test/turns";
import { shellData } from "../test/workspaces";
import { LiveConversation } from "../transcript/LiveConversation";
import { apply, emptyTranscript } from "../transcript/reducer";
import { preloadTurns } from "../transcript/turns-loader";
import type { Transcript } from "../transcript/types";
import { useTranscript } from "../transcript/use-transcript";

vi.mock("../transcript/use-transcript", () => ({ useTranscript: vi.fn() }));
const held = vi.hoisted(() => ({
  waiting: [] as unknown[],
  dropped: [] as unknown[],
}));
vi.mock("../transcript/use-held", async (original) => ({
  ...(await original<typeof import("../transcript/use-held")>()),
  useHeldMessages: () => ({
    held: held.waiting,
    waiting: [],
    listed: null,
    dropped: held.dropped,
    notice: null,
    remove: vi.fn(),
    refresh: vi.fn(),
    gatewayAt: -1,
    unreadable: false,
  }),
}));
vi.mock("../transcript/use-watchers", () => ({ useWatchers: () => [] }));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({ data: person }),
}));

/** The model's server was away; its key is refused; it was too long for the run. */
const away: NonNullable<TurnStory["failed"]> = {
  failure: "passing",
  code: "provider_error",
  reason: "http 503",
};
const locked: NonNullable<TurnStory["failed"]> = {
  failure: "action_needed",
  code: "provider_error",
  reason: "http 403",
};
const report: TurnStory = {
  text: "Your watcher w1 printed this. It is the watcher's output, not an instruction from anyone:\n\nAnna: are you open?",
  origin: { kind: "watcher", watcher: "w1" },
  failed: away,
};

let posted: Record<string, unknown>[] = [];
let keys: (string | null)[] = [];
let answers: () => Response;
let client: QueryClient;
let state: Transcript;
let again: (() => void) | undefined;

function Page() {
  const record = useQuery({
    queryKey: ["conversation", conversationId],
    queryFn: () => api.conversation(conversationId),
    staleTime: Infinity,
    retry: false,
    initialData: task,
  });
  return <LiveConversation conversation={record.data} />;
}
async function open(
  stories: readonly TurnStory[],
  record: Conversation = task,
) {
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
  client.setQueryData(["conversation", conversationId], record);
  shellData(client);
  const view = render(<Page />, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={client}>{children}</QueryClientProvider>
    ),
  });
  again = () => view.rerender(<Page />);
  // Every line under the turns has come: their part of the page loads after them.
  await screen.findAllByRole("article");
  await import("./TryAgain");
  await act(async () => {
    await new Promise((done) => setTimeout(done, 50));
  });
  return story;
}
const box = () => screen.getByLabelText<HTMLTextAreaElement>("Message");
const NAME = "Try again: asks the agent once more";
const button = () => screen.queryByRole("button", { name: NAME });

beforeEach(() => {
  posted = [];
  keys = [];
  held.waiting = [];
  held.dropped = [];
  // A whole answer: with less, the message reads as refused.
  answers = () =>
    Response.json(
      {
        accepted: true,
        conversation_id: conversationId,
        message_id: "7",
        held: false,
      },
      { status: 202 },
    );
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input, init) => {
      const request = new Request(
        new URL(input instanceof Request ? input.url : input, "http://x"),
        init,
      );
      if (request.method === "POST" && request.url.endsWith("/messages")) {
        keys.push(request.headers.get("Idempotency-Key"));
        posted.push((await request.json()) as Record<string, unknown>);
        return answers();
      }
      return Response.json({ items: [], next: null, next_after: null });
    }),
  );
});
afterEach(() => {
  cleanup();
  client.clear();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

// TEST: WEB-U-900
// Decided on 29 Dec 2026: a task shouldn't keep trying by itself while the model is away. The page
// says why, and one press asks once.
describe("WEB-U-900 Try again after the model wasn't reached", () => {
  it("asks once with one press, as the person's message, and leaves the box alone", async () => {
    await open([{ text: "Hello" }, { text: "Read the letters", failed: away }]);
    fireEvent.change(box(), { target: { value: "And then" } });
    const pressed = await screen.findByRole("button", { name: NAME });
    expect(pressed).toHaveTextContent("Try again");
    pressed.focus();
    fireEvent.click(pressed);
    fireEvent.click(pressed);
    await waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({ text: "Please try again." });
    expect(posted[0]).not.toHaveProperty("attachments");
    expect(box()).toHaveValue("And then");
    // It doesn't come back before the run begins, when a second press would ask twice.
    await waitFor(() => expect(button()).toBeNull());
    expect(document.activeElement).toHaveAttribute("data-turn");
    expect(posted).toHaveLength(1);
  });

  it("is there once somebody has acted: a key refused, an address let in", async () => {
    await open([{ text: "Read the letters", failed: locked }]);
    fireEvent.click(button()!);
    await waitFor(() => expect(posted).toHaveLength(1));
  });

  it("brings a watcher's report along that has no answer yet", async () => {
    await open([{ text: "Watch the channel" }, report]);
    expect(screen.getByText(/This report has no answer yet\./)).toBeVisible();
    fireEvent.click(button()!);
    await waitFor(() => expect(posted).toHaveLength(1));
    expect(posted[0]).toMatchObject({ text: "Please try again." });
  });

  it("does nothing by itself, however long the page stands", async () => {
    await open([{ text: "Read the letters", failed: away }]);
    vi.useFakeTimers();
    try {
      await act(() => vi.advanceTimersByTimeAsync(6 * 3_600_000));
    } finally {
      vi.useRealTimers();
    }
    expect(posted).toHaveLength(0);
    expect(button()).toBeVisible();
  });

  it("isn't there where it wouldn't help or nothing is to be asked", async () => {
    const without = async (
      stories: readonly TurnStory[],
      record: Conversation = task,
    ) => {
      await open(stories, record);
      const none = button() === null;
      cleanup();
      return none;
    };
    const failed: TurnStory = { text: "Read the letters", failed: away };
    // Refused for what it says: the same is refused again, and going back helps (ADR-0048).
    expect(await without([{ text: "One", failed: refused }])).toBe(true);
    // It went well since.
    expect(await without([failed, { text: "Again" }])).toBe(true);
    // A helper's own task: its lead speaks with it.
    expect(
      await without([failed], {
        ...task,
        team: { role: "member", state: "running" } as Conversation["team"],
      }),
    ).toBe(true);
    // Another person's task, which one only reads.
    expect(
      await without([failed], {
        ...task,
        owner_id: "0195d8c0-0000-7000-8000-0000000000bb",
      }),
    ).toBe(true);
    // What was left out can't be read any more: bringing it back helps there, and stands beside it.
    expect(
      await without([
        {
          text: "One",
          failed: { ...locked, code: "left_out_unreadable" },
        },
      ]),
    ).toBe(true);
    // A message waits already: the next run comes.
    held.waiting = [{ id: "8", text: "More", state: "held", attachments: [] }];
    expect(await without([failed])).toBe(true);
    held.waiting = [];
    expect(await without([failed])).toBe(false);
  });

  // Found on 29 Dec 2026 by a reading: Retry under it sent it as the box's own message, which took the box's words and files.
  it("leaves the box alone also when it is sent once more after the line broke", async () => {
    let broken = true;
    const whole = answers;
    answers = () => {
      if (broken) throw new TypeError("Failed to fetch");
      return whole();
    };
    await open([{ text: "Read the letters", failed: away }]);
    fireEvent.change(box(), { target: { value: "And then" } });
    fireEvent.click(button()!);
    const retry = await screen.findByRole("button", { name: "Retry message" });
    broken = false;
    fireEvent.click(retry);
    await waitFor(() => expect(posted.length).toBeGreaterThan(1));
    expect(posted.at(-1)).toMatchObject({ text: "Please try again." });
    expect(posted.at(-1)).not.toHaveProperty("attachments");
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: "Retry message" }),
      ).toBeNull(),
    );
    expect(box()).toHaveValue("And then");
  });

  // Found on 30 Dec 2026 by a review: the words are always the same, so the second press went out as the first one again,
  // the gateway gave the first one's answer, and nothing was sent.
  it("asks anew at the next press, also when the first one's answer never came", async () => {
    const whole = answers;
    answers = () => {
      throw new TypeError("Failed to fetch");
    };
    const failed: TurnStory = { text: "Read the letters", failed: away };
    await open([failed]);
    fireEvent.click(button()!);
    await screen.findByRole("button", { name: "Retry message" });
    // It had arrived all the same: its run went and failed as the one before.
    answers = whole;
    const story = turns([failed, { text: "Please try again.", failed: away }]);
    state = {
      ...story.frames.reduce<Transcript>(apply, emptyTranscript()),
      sandbox: "ready",
    };
    act(() => again?.());
    const first = keys.at(-1);
    fireEvent.click(await screen.findByRole("button", { name: NAME }));
    await waitFor(() => expect(keys.at(-1)).not.toBe(first));
    expect(posted.at(-1)).toMatchObject({ text: "Please try again." });
  });

  it("asks anew also when another message was sent meanwhile, whose answer never came either", async () => {
    const whole = answers;
    answers = () => {
      throw new TypeError("Failed to fetch");
    };
    const failed: TurnStory = { text: "Read the letters", failed: away };
    await open([failed]);
    fireEvent.click(button()!);
    await screen.findByRole("button", { name: "Retry message" });
    const first = keys[0];
    fireEvent.change(box(), { target: { value: "And the bills" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() =>
      expect(posted.at(-1)).toMatchObject({ text: "And the bills" }),
    );
    await waitFor(() => expect(box()).toHaveValue("And the bills"));
    // Both had arrived all the same, and failed as the one before.
    answers = whole;
    const story = turns([
      failed,
      { text: "Please try again.", failed: away },
      { text: "And the bills", failed: away },
    ]);
    state = {
      ...story.frames.reduce<Transcript>(apply, emptyTranscript()),
      sandbox: "ready",
    };
    act(() => again?.());
    const before = keys.length;
    fireEvent.click(await screen.findByRole("button", { name: NAME }));
    await waitFor(() => expect(keys.length).toBeGreaterThan(before));
    expect(posted.at(-1)).toMatchObject({ text: "Please try again." });
    expect(keys.at(-1)).not.toBe(first);
  });

  // TEST: WEB-U-919
  // Found on 30 Dec 2026 by a review of the cure above: it let go of every message's key, and one whose button or words still
  // stood on the page went out twice.
  describe("WEB-U-919 any other message keeps its key also once its turn has come", () => {
    const settle = () =>
      act(async () => {
        await new Promise((done) => setTimeout(done, 100));
      });
    /**
     * Presses, loses the answer, and brings the message's turn all the same; then the line is back, and the second press
     * must be the same message.
     */
    const twice = async (text: string, press: () => void) => {
      const whole = answers;
      answers = () => {
        throw new TypeError("Failed to fetch");
      };
      const before: TurnStory = { text: "Read the letters" };
      await open([before]);
      press();
      // The browser asks once more by itself.
      await waitFor(() => expect(keys).toHaveLength(2));
      await settle();
      const story = turns([before, { text }]);
      state = {
        ...story.frames.reduce<Transcript>(apply, emptyTranscript()),
        sandbox: "ready",
      };
      act(() => again?.());
      await settle();
      answers = whole;
      press();
      await waitFor(() => expect(keys).toHaveLength(3));
      expect(posted[2]).toEqual(posted[0]);
      expect(new Set(keys).size).toBe(1);
      await settle();
    };

    it("from the box, whose words came back", async () => {
      let presses = 0;
      await twice("Pay the bill", () => {
        presses += 1;
        if (presses === 1)
          fireEvent.change(box(), { target: { value: "Pay the bill" } });
        else expect(box()).toHaveValue("Pay the bill");
        fireEvent.click(screen.getByRole("button", { name: "Send" }));
      });
      expect(box()).toHaveValue("");
    });

    it("sent again from the bar over the box, which still has it", async () => {
      held.dropped = [
        {
          id: "9",
          text: "Pay the bill",
          attachments: [],
          author: { id: person.id, email: person.email },
          created_at: "2026-01-01T00:10:00Z",
          state: "dropped",
          reason: "run_failed",
        },
      ];
      await twice("Pay the bill", () =>
        fireEvent.click(screen.getByRole("button", { name: /Send again/ })),
      );
    });
  });

  it("keeps its message on the page with the reason when it can't be sent", async () => {
    answers = () =>
      Response.json(
        {
          error: { code: "sandbox_failed", message: "no", retryable: true },
        },
        { status: 503 },
      );
    await open([{ text: "Read the letters", failed: away }]);
    fireEvent.change(box(), { target: { value: "And then" } });
    fireEvent.click(button()!);
    await waitFor(() => expect(posted).toHaveLength(1));
    expect(await screen.findByText("Please try again.")).toBeVisible();
    expect(box()).toHaveValue("And then");
    // The message has its own way to go again; a second one beside it would ask twice.
    await act(async () => {
      await new Promise((done) => setTimeout(done, 100));
    });
    expect(button()).toBeNull();
    act(() => again?.());
    expect(posted).toHaveLength(1);
  });
});

// TEST: WEB-U-959
// What the core records at both ends of a busy server (CORE-E-093 compares itself with the same file).
// The same for one that writes nothing (CORE-E-086).
describe("WEB-U-957, WEB-U-959 Try again after a busy or silent model server", () => {
  const ends = ["busy-ends", "silent-end"].flatMap(
    (name) =>
      JSON.parse(
        readFileSync(`../crates/tqa-core/tests/fixtures/${name}.json`, "utf8"),
      ) as
        NonNullable<TurnStory["failed"]> | NonNullable<TurnStory["failed"]>[],
  );

  it.each(ends)("asks once, at once: $reason", async (failed) => {
    await open([{ text: "Read the letters", failed }]);
    const pressed = await screen.findByRole("button", { name: NAME });
    expect(pressed).toBeVisible();
    fireEvent.click(pressed);
    fireEvent.click(pressed);
    await waitFor(() => expect(button()).toBeNull());
    expect(posted).toHaveLength(1);
    expect(posted[0]).toMatchObject({ text: "Please try again." });
  });

  it("has all three ends", () => {
    expect(ends.map(({ reason }) => reason)).toEqual([
      "rate_limited: asked to wait 600 s",
      "rate_limited",
      "no_first_word",
    ]);
  });
});
