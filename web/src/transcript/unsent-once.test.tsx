import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import type { Conversation, QueuedMessage } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { sentBody } from "../test/sent-body";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";
import { UNSENT_KEY, unsent } from "../unsent/boxes";
import "../unsent/restore";
import { returned } from "../unsent/store";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("../api/upload", () => ({
  uploadFile: () =>
    Promise.resolve({ path: "uploads/plan.pdf", name: "plan.pdf", size: 4 }),
}));
vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
/** WEB-U-644: the tab's own message is never withdrawn, so only the render can keep it from standing twice. */
const kept = vi.hoisted(() => ({ prompt: false }));
vi.mock("./use-actions", async (real) => {
  const actual = await real<typeof import("./use-actions")>();
  return {
    ...actual,
    useActions: (...args: Parameters<typeof actual.useActions>) => {
      const actions = actual.useActions(...args);
      return kept.prompt ? { ...actions, withdraw: () => undefined } : actions;
    },
  };
});
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
const role = vi.hoisted(() => ({ now: "member" }));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
      role: role.now,
      limits: { upload_bytes: 1024 },
      features: { agent_teams: false },
    },
  }),
}));
const conversation: Conversation = {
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
  workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
  mcp_servers: [],
  connectors: [],
  team: null,
};
const TEXT =
  "A customer asks:\n\nCan you make 12 chairs by Friday?\nOak, please, and " +
  "with the old backs. ".repeat(12) +
  "END";
const record = (
  id: string,
  text: string,
  more: Partial<QueuedMessage> = {},
): QueuedMessage => ({
  id,
  text,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-01-01T00:10:00Z",
  state: "dropped",
  reason: "sandbox_failed",
  ...more,
});

/** The stream's view of the task, which the test moves on as the gateway would. */
let now: Transcript;
let list: QueuedMessage[] | "unreadable";
/** The gateway keeps the list and takes messages out of it, but no page can read it for now. */
let away: boolean;
/** What the gateway says to each message in turn; the last answer goes on. */
let answers: ("taken" | "unstarted" | "refused" | "no engine")[];
/** The answers wait for it. */
let held: Promise<void> | null;
const sent: { text: string; attachments?: string[] }[] = [];

function page() {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  const view = () => (
    <QueryClientProvider client={cache}>
      <LiveConversation conversation={conversation} />
    </QueryClientProvider>
  );
  const result = render(view());
  return async (next: Partial<Transcript> = {}) => {
    now = { ...now, ...next };
    vi.mocked(useTranscript).mockReturnValue({
      transcript: now,
      connection: "live",
    });
    result.rerender(view());
    await settle();
  };
}
const settle = () =>
  act(() => new Promise((resolve) => setTimeout(resolve, 60)));
const box = () =>
  screen.getByRole<HTMLTextAreaElement>("textbox", { name: "Message" });
const cards = () => screen.queryAllByRole("article", { name: "Your message" });
// The bar over the box where messages that weren't sent stand: the list of other turns, under the waiting block.
const bar = () =>
  screen.queryByRole("list", { name: "Other turns for the agent" });
const button = (name: string) => screen.queryAllByRole("button", { name });
const gone = vi.fn();
async function send(text: string) {
  fireEvent.change(box(), { target: { value: text } });
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
  await settle();
}
/** The stream says that the environment failed, and that the list has changed. */
const failed = (): Partial<Transcript> => ({
  ...apply(
    { ...now, sandbox: "failed" },
    {
      type: "error",
      code: "sandbox_failed",
      message: "Private diagnostic",
      retryable: true,
    },
  ),
  heldVersion: now.heldVersion + 1,
});
/** Exactly one place: the card, whole, with what to do next. */
function onlyOnItsCard(text: string, at = 0, of = 1) {
  expect(cards()).toHaveLength(of);
  const card = within(cards()[at]!);
  expect(cards()[at]!.querySelector(".message-text")?.textContent).toBe(text);
  expect(cards()[at]).toHaveTextContent(
    "Not sent. The task's environment couldn't be started. Send the message again; if it fails again, choose another environment or ask an administrator.",
  );
  expect(card.getByRole("button", { name: "Send again" })).toBeEnabled();
  expect(card.getByRole("button", { name: "Dismiss" })).toBeEnabled();
  expect(bar()).toBeNull();
  expect(box()).toHaveValue("");
  expect(button("Retry message")).toHaveLength(0);
}

beforeEach(() => {
  now = emptyTranscript();
  role.now = "member";
  list = [];
  away = false;
  answers = ["taken"];
  sent.length = 0;
  held = null;
  gone.mockClear();
  vi.mocked(useTranscript).mockReturnValue({
    transcript: now,
    connection: "live",
  });
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
  vi.spyOn(api, "queuedMessages").mockImplementation(() =>
    away || list === "unreadable"
      ? Promise.reject(new ApiError(503, "store_unavailable", "refused"))
      : Promise.resolve({ items: list }),
  );
  vi.spyOn(api, "cancelQueuedMessage").mockImplementation((_, id) => {
    gone(id);
    if (list !== "unreadable") list = list.filter((item) => item.id !== id);
    return Promise.resolve(undefined);
  });
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input, init) => {
      if (typeof input !== "string" || !input.endsWith("/messages"))
        return Response.json({ items: [] });
      const answer = answers[Math.min(sent.length, answers.length - 1)];
      sent.push(sentBody(init?.body) as (typeof sent)[number]);
      await (held ?? new Promise((resolve) => setTimeout(resolve, 10)));
      if (answer === "refused" || answer === "no engine")
        return Response.json(
          {
            error: {
              code:
                answer === "refused" ? "busy" : "decision_engine_unavailable",
              message: "No.",
              retryable: true,
            },
          },
          { status: 409 },
        );
      return Response.json(
        {
          accepted: true,
          conversation_id: conversationId,
          message_id: "7",
          held: false,
        },
        {
          status: 202,
          headers:
            answer === "unstarted"
              ? { "x-tqa-execution-status": "failed" }
              : {},
        },
      );
    }),
  );
});
afterEach(async () => {
  kept.prompt = false;
  cleanup();
  await settle();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  sessionStorage.clear();
  returned.clear();
  unsent.returned = false;
});

// Seen in real use of the 18.5.0 candidate (16 Dec 2026): after a failed start one message stood on its card, in the bar over
// the box and in the box, each with its own way to send it, and sent from the box it stayed in the bar as not sent.
describe("WEB-U-637 a message whose environment didn't start stands in one place", () => {
  it.each(["taken", "unstarted"] as const)(
    "sent here, the answer being %s: whole on its card, in no other place",
    async (answer) => {
      answers = [answer];
      const stream = page();
      await settle();
      await send(TEXT);
      list = [record("7", TEXT)];
      await stream(failed());
      onlyOnItsCard(TEXT);
      expect(screen.getByLabelText("Run status")).toHaveAttribute(
        "data-short",
        "Not sent",
      );
      // Said once: no line above the conversation beside the card's.
      expect(
        screen
          .getAllByText(/couldn't be started/)
          .filter((one) => !one.classList.contains("sr-only")),
      ).toHaveLength(1);
    },
  );

  it("keeps the tab's own card, and the box empty, until the list has it", async () => {
    const stream = page();
    await settle();
    await send(TEXT);
    await stream(failed());
    expect(cards()).toHaveLength(1);
    expect(cards()[0]).toHaveTextContent("Not sent.");
    expect(box()).toHaveValue("");
    list = [record("7", TEXT)];
    await stream({ heldVersion: now.heldVersion + 1 });
    onlyOnItsCard(TEXT);
  });

  it("is on the same card after a reload and in another tab", async () => {
    list = [record("7", TEXT)];
    now = { ...now, sandbox: "failed" };
    const stream = page();
    await stream();
    onlyOnItsCard(TEXT);
    expect(screen.getByLabelText("Run status")).toHaveAttribute(
      "data-short",
      "Not sent",
    );
  });

  it("leaves the box that had kept it as the page went, and asks for no file", async () => {
    sessionStorage.setItem(
      UNSENT_KEY,
      JSON.stringify({
        [`task:${conversationId}`]: {
          account: ME,
          text: TEXT,
          files: true,
          mode: "text",
          at: Date.now(),
        },
      }),
    );
    list = "unreadable";
    const stream = page();
    await stream();
    // Nothing else has it yet.
    expect(box()).toHaveValue(TEXT);
    list = [record("7", TEXT, { attachments: ["uploads/plan.pdf"] })];
    await stream({ heldVersion: now.heldVersion + 1 });
    onlyOnItsCard(TEXT);
    expect(screen.queryByText(/attach/i)).toBeNull();
  });

  it("names its files and sends them again with it", async () => {
    list = [record("7", TEXT, { attachments: ["uploads/plan.pdf"] })];
    const stream = page();
    await stream();
    onlyOnItsCard(TEXT);
    expect(cards()[0]).toHaveTextContent("plan.pdf");
    fireEvent.click(button("Send again")[0]!);
    await settle();
    expect(sent).toEqual([{ text: TEXT, attachments: ["uploads/plan.pdf"] }]);
    expect(gone).toHaveBeenCalledExactlyOnceWith("7");
  });

  it.each(["taken", "unstarted"] as const)(
    "takes its file out of the box with it, the answer being %s",
    async (answer) => {
      answers = [answer];
      const stream = page();
      await settle();
      fireEvent.change(document.querySelector('input[type="file"]')!, {
        target: { files: [new File(["plan"], "plan.pdf")] },
      });
      await settle();
      expect(button("Remove plan.pdf")).toHaveLength(1);
      await send(TEXT);
      expect(sent[0]?.attachments).toEqual(["uploads/plan.pdf"]);
      list = [record("7", TEXT, { attachments: ["uploads/plan.pdf"] })];
      await stream(failed());
      onlyOnItsCard(TEXT);
      expect(button("Remove plan.pdf")).toHaveLength(0);
      expect(screen.getAllByText("plan.pdf")).toHaveLength(1);
    },
  );

  it("is on its card, its file with it, when the failure comes before the answer", async () => {
    const stream = page();
    await settle();
    fireEvent.change(document.querySelector('input[type="file"]')!, {
      target: { files: [new File(["plan"], "plan.pdf")] },
    });
    await settle();
    let answer = () => {};
    held = new Promise((resolve) => {
      answer = resolve;
    });
    await send(TEXT);
    list = [record("7", TEXT, { attachments: ["uploads/plan.pdf"] })];
    await stream(failed());
    answer();
    await settle();
    onlyOnItsCard(TEXT);
    expect(button("Remove plan.pdf")).toHaveLength(0);
  });

  it("waits while another message is on its way, and leaves that one alone", async () => {
    list = [record("7", TEXT)];
    const stream = page();
    await stream();
    let answer = () => {};
    held = new Promise((resolve) => {
      answer = resolve;
    });
    await send("And two tables");
    fireEvent.click(button("Send again")[0]!);
    await settle();
    expect(cards().at(-1)).toHaveTextContent("And two tables");
    expect(cards()).toHaveLength(2);
    answer();
    await settle();
    expect(sent.map(({ text }) => text)).toEqual(["And two tables"]);
    expect(gone).not.toHaveBeenCalled();
  });

  it("is sent once by two quick presses, its card saying so meanwhile", async () => {
    list = [record("7", TEXT)];
    const stream = page();
    await stream();
    const again = button("Send again")[0]!;
    fireEvent.click(again);
    fireEvent.click(again);
    expect(cards()).toHaveLength(1);
    expect(cards()[0]).toHaveTextContent("Sending…");
    await settle();
    expect(sent).toHaveLength(1);
    expect(button("Send again")).toHaveLength(0);
  });

  it.each(["taken", "unstarted"] as const)(
    "has one card after it failed again, the answer being %s",
    async (answer) => {
      list = [record("7", TEXT)];
      const stream = page();
      await stream();
      answers = [answer];
      fireEvent.click(button("Send again")[0]!);
      await settle();
      list = [...list, record("8", TEXT)];
      await stream(failed());
      onlyOnItsCard(TEXT);
      expect(gone).toHaveBeenCalledExactlyOnceWith("7");
    },
  );

  it("stays on its card when sending it again is refused, and says why", async () => {
    list = [record("7", TEXT)];
    const stream = page();
    await stream();
    answers = ["refused"];
    fireEvent.click(button("Send again")[0]!);
    await settle();
    onlyOnItsCard(TEXT);
    expect(gone).not.toHaveBeenCalled();
    expect(
      screen.getByText(/^The task was busy with another run\./),
    ).toBeVisible();
  });

  // The same code names a message that the gateway keeps and one that it refused before it kept anything.
  it("stays on its card when its decision engine is still off", async () => {
    list = [record("7", TEXT, { reason: "decision_engine_unavailable" })];
    const stream = page();
    await stream();
    answers = ["no engine"];
    fireEvent.click(button("Send again")[0]!);
    await settle();
    expect(sent).toHaveLength(1);
    expect(gone).not.toHaveBeenCalled();
    expect(cards()).toHaveLength(1);
    expect(cards()[0]!.querySelector(".message-text")?.textContent).toBe(TEXT);
    expect(button("Send again")[0]).toBeEnabled();
  });

  it("is back in the box when its decision engine is off and nothing was kept", async () => {
    const stream = page();
    await stream();
    answers = ["no engine"];
    await send(TEXT);
    expect(gone).not.toHaveBeenCalled();
    expect(box()).toHaveValue(TEXT);
  });

  it("goes with Dismiss", async () => {
    list = [record("7", TEXT)];
    const stream = page();
    await stream();
    fireEvent.click(button("Dismiss")[0]!);
    await settle();
    expect(gone).toHaveBeenCalledExactlyOnceWith("7");
    expect(cards()).toHaveLength(0);
    expect(box()).toHaveValue("");
  });

  it("leaves what is being written in the box", async () => {
    const stream = page();
    await settle();
    await send(TEXT);
    await stream(failed());
    fireEvent.change(box(), { target: { value: "And two tables" } });
    list = [record("7", TEXT)];
    await stream({ heldVersion: now.heldVersion + 1 });
    expect(box()).toHaveValue("And two tables");
    expect(cards()).toHaveLength(1);
    expect(bar()).toBeNull();
  });

  it("is in the box when the list can't be read, and leaves it when it can", async () => {
    const stream = page();
    await settle();
    await send(TEXT);
    list = "unreadable";
    await stream(failed());
    expect(box()).toHaveValue(TEXT);
    list = [record("7", TEXT)];
    await stream({ heldVersion: now.heldVersion + 1 });
    onlyOnItsCard(TEXT);
  });

  it("has a card for each of two, in their order", async () => {
    list = [
      record("7", TEXT),
      record("8", "And two tables", { reason: "runtime_start_failed" }),
    ];
    const stream = page();
    await stream();
    onlyOnItsCard(TEXT, 0, 2);
    expect(cards()[1]).toHaveTextContent("And two tables");
    expect(cards()[1]).toHaveTextContent("The agent stopped while starting.");
  });

  // WEB-U-817: sent again it can only fail again.
  it("offers no Send again where the task can't go on, and does where memory was short", async () => {
    list = [
      record("7", TEXT, { cause: "history" }),
      record("8", "And two tables", { cause: "memory" }),
    ];
    const stream = page();
    await stream();
    expect(cards()).toHaveLength(2);
    const again = (card: number) =>
      within(cards()[card] as HTMLElement).queryByRole("button", {
        name: "Send again",
      });
    expect(cards()[0]).toHaveTextContent(
      "Start a new task in the same workspace",
    );
    expect(again(0)).toBeNull();
    expect(again(1)).not.toBeNull();
  });

  // WEB-U-822: whoever can help is named, an administrator reads their own step, and the cause itself only they see.
  it.each([
    [
      "image",
      "member",
      "Not sent. Something is wrong with this environment. Choose another one, or ask an administrator to look at it.",
    ],
    [
      "image",
      "admin",
      "Not sent. Something is wrong with this environment. Choose another one, or look at it in Settings › Administration › Environments.",
    ],
    [
      "host",
      "member",
      "Not sent. It isn't your message: an administrator has to look at the server. Send it again once they have.",
    ],
    [
      "host",
      "admin",
      "Not sent. It isn't the message. Look in the gateway's log for the reason, then send it again.",
    ],
    [
      "slow",
      "member",
      "Not sent. Starting took too long. Send the message again; if it happens again, ask an administrator.",
    ],
    [
      "slow",
      "admin",
      "Not sent. Starting took too long. Send the message again; if it happens again, look in the gateway's log for the reason.",
    ],
  ] as const)(
    "says who can help when the cause is %s, to a %s",
    async (cause, who, words) => {
      role.now = who;
      const why = (): Partial<Transcript> =>
        apply(
          { ...now, sandbox: "failed" },
          {
            type: "error",
            code: "sandbox_failed",
            cause,
            message: "Private diagnostic",
            retryable: true,
          },
        );
      const stream = page();
      await settle();
      // Nobody on this page sent it: only the header says so.
      await stream(why());
      expect(screen.getByText(words.slice("Not sent. ".length))).toBeVisible();
      await send(TEXT);
      // The failure comes before the list: its own message says so, and its words don't go back into the box.
      await stream(why());
      expect(cards()).toHaveLength(1);
      expect(cards()[0]).toHaveTextContent(words);
      expect(box()).toHaveValue("");
      list = [record("7", TEXT, { cause })];
      await stream({ heldVersion: now.heldVersion + 1 });
      expect(cards()).toHaveLength(1);
      expect(cards()[0]).toHaveTextContent(words);
      expect(cards()[0]!.textContent.includes(`Cause: ${cause}`)).toBe(
        who === "admin",
      );
      expect(
        within(cards()[0]!).getByRole("button", { name: "Send again" }),
      ).toBeEnabled();
      expect(box()).toHaveValue("");
      // The header and the card, in the same words (WEB-U-638).
      const told = screen.queryAllByText(/It isn't|is wrong|took too/);
      expect(told.map((place) => place.textContent)).toEqual([words, words]);
    },
  );

  it("goes back to the bar once a later run has started, and only there", async () => {
    list = [record("7", TEXT)];
    const stream = page();
    const run = (startedAt: string): Partial<Transcript> => ({
      run: { id: "r1", status: "completed" },
      runs: { r1: { startedAt, finishedAt: startedAt } } as never,
    });
    await stream(run("2026-01-01T00:05:00Z"));
    onlyOnItsCard(TEXT);
    await stream(run("2026-01-01T00:15:00Z"));
    expect(cards()).toHaveLength(0);
    expect(bar()).toHaveTextContent("A customer asks:");
    expect(box()).toHaveValue("");
  });

  it("leaves a message whose run was stopped or failed in the bar", async () => {
    list = [
      record("7", "Stopped", { reason: "run_cancelled" }),
      record("8", "Failed", { reason: "run_failed" }),
    ];
    const stream = page();
    await stream();
    expect(cards()).toHaveLength(0);
    expect(within(bar()!).getAllByRole("listitem")).toHaveLength(2);
  });

  it("leaves another's message to them, and no person's turn in the bar", async () => {
    list = [
      record("7", TEXT, {
        author: { id: "someone-else", email: "ben@example.invalid" },
      }),
      record("8", "Anna: open?", {
        origin: { kind: "watcher", watcher: "w1" },
      }),
    ];
    conversation.owner_id = "a-third-person";
    try {
      const stream = page();
      await stream();
      expect(cards()).toHaveLength(1);
      expect(button("Send again")).toHaveLength(1);
      // Dismiss is its author's and the owner's, as in the bar.
      expect(
        within(cards()[0]!).queryByRole("button", { name: "Dismiss" }),
      ).toBeNull();
      expect(within(bar()!).getAllByRole("listitem")).toHaveLength(1);
    } finally {
      conversation.owner_id = ME;
    }
  });

  it("keeps a message that the gateway never stored as it was: its card and the box", async () => {
    answers = ["refused"];
    page();
    await settle();
    await send(TEXT);
    expect(cards()).toHaveLength(1);
    expect(button("Retry message")).toHaveLength(1);
    expect(box()).toHaveValue(TEXT);
    // WEB-U-781: its text stands once, in the box; an edit there brings it back to the card, whose Retry sends it.
    expect(cards()[0]).not.toHaveTextContent("Can you make 12 chairs");
    fireEvent.change(box(), { target: { value: "Something else" } });
    expect(cards()[0]).toHaveTextContent("Can you make 12 chairs");
  });
});

// Found on 17 Dec 2026, once the list was read again by itself after a fault (1, 2, 4, then 8 s): what waited for the
// list to be read waited for all of that.
describe("WEB-U-641 a message that wasn't sent, while the list can't be read", () => {
  const OTHER = "And two tables";
  const readsLater = () =>
    act(() => new Promise((resolve) => setTimeout(resolve, 1_300)));

  it("is sent again at once after another one was, each once, and no old card comes back", async () => {
    list = [record("7", TEXT), record("8", OTHER)];
    const stream = page();
    await stream();
    away = true;
    fireEvent.click(button("Send again")[0]!);
    await settle();
    expect(gone).toHaveBeenCalledExactlyOnceWith("7");
    expect(button("Send again")).toHaveLength(1);
    // The stream says that the first one's turn is there.
    await stream({
      items: [
        { kind: "user", id: "user-7", text: TEXT, attachments: [] },
      ] as never,
    });
    fireEvent.click(button("Send again")[0]!);
    await settle();
    expect(sent.map(({ text }) => text)).toEqual([TEXT, OTHER]);
    expect(gone.mock.calls).toEqual([["7"], ["8"]]);
    expect(button("Send again")).toHaveLength(0);
    // Neither while the list is asked for again, nor once it is there.
    await readsLater();
    expect(button("Send again")).toHaveLength(0);
    away = false;
    await stream({ heldVersion: now.heldVersion + 1 });
    expect(button("Send again")).toHaveLength(0);
    expect(sent).toHaveLength(2);
  });

  it("goes with Dismiss at once, and stays gone", async () => {
    list = [record("7", TEXT)];
    const stream = page();
    await stream();
    away = true;
    fireEvent.click(button("Dismiss")[0]!);
    await settle();
    expect(cards()).toHaveLength(0);
    await readsLater();
    expect(cards()).toHaveLength(0);
  });

  it("keeps its card when it can't be taken out, and says so", async () => {
    list = [record("7", TEXT), record("8", OTHER)];
    const stream = page();
    await stream();
    away = true;
    vi.spyOn(api, "cancelQueuedMessage").mockRejectedValue(
      new ApiError(503, "store_unavailable", "refused"),
    );
    fireEvent.click(button("Dismiss")[0]!);
    await settle();
    onlyOnItsCard(TEXT, 0, 2);
    expect(screen.getByText("That didn't work. Try again.")).toBeVisible();
    await readsLater();
    onlyOnItsCard(TEXT, 0, 2);
  });

  it("is in the box from the first try that failed, and on its card only from the second", async () => {
    const stream = page();
    await settle();
    await send(TEXT);
    away = true;
    await stream(failed());
    expect(box()).toHaveValue(TEXT);
    list = [record("7", TEXT)];
    away = false;
    await readsLater();
    onlyOnItsCard(TEXT);
  });

  it("leaves the box alone once the person has changed the text there", async () => {
    const stream = page();
    await settle();
    await send(TEXT);
    away = true;
    await stream(failed());
    fireEvent.change(box(), { target: { value: "Only 10 chairs" } });
    list = [record("7", TEXT)];
    away = false;
    await readsLater();
    expect(cards()).toHaveLength(1);
    expect(box()).toHaveValue("Only 10 chairs");
  });
});

// Seen in a browser on the 18.5.1 train (18 Dec 2026): for a frame the tab that sent it showed the message twice, its card
// and its own failed message, until an effect withdrew the second (WEB-E2E-176 found two "Not sent" lines).
describe("WEB-U-644 a message whose environment didn't start is on its card alone, from the first render", () => {
  it.each(["taken", "unstarted"] as const)(
    "the answer being %s, without the tab's own message ever withdrawn",
    async (answer) => {
      kept.prompt = true;
      answers = [answer];
      const stream = page();
      await settle();
      await send(TEXT);
      list = [record("7", TEXT)];
      await stream(failed());
      const its = cards().filter(
        (card) => card.querySelector(".message-text")?.textContent === TEXT,
      );
      expect(its).toHaveLength(1);
      // What a screen reader gets: the reason once on the page, never as an alert (a card is none, WEB-U-637), and the
      // header's status says it.
      expect(
        screen
          .getAllByText(/couldn't be started/)
          .filter((one) => !one.classList.contains("sr-only")),
      ).toHaveLength(1);
      expect(
        screen
          .queryAllByRole("alert")
          .filter((alert) =>
            /couldn't be started/.test(alert.textContent ?? ""),
          ),
      ).toHaveLength(0);
      expect(
        within(screen.getByLabelText("Run status")).getByRole("status"),
      ).toHaveTextContent(/couldn't be started/);
    },
  );
});

// WEB-U-586 on the card of a message that wasn't sent (WEB-U-637): its Dismiss or Send again, pressed from the
// keyboard, goes with its card, and the box takes the focus rather than the page.
describe("WEB-U-586 a not-sent message's card hands the focus to the box when it goes", () => {
  it.each(["Dismiss", "Send again"] as const)("with %s", async (name) => {
    list = [record("7", TEXT)];
    const stream = page();
    await stream();
    const action = button(name)[0]!;
    action.focus();
    fireEvent.click(action);
    await settle();
    // Dismiss takes the card away; Send again leaves the message's sending card, without the button.
    expect(button(name)).toHaveLength(0);
    await waitFor(() => expect(box()).toHaveFocus());
  });
});
