import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import type { Conversation, QueuedMessage } from "../protocol/generated/api";
import { conversationId, frame, runId } from "../test/frames";
import { sentBody } from "../test/sent-body";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";
import { unsent } from "../unsent/boxes";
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
/** The person's role, an administrator's where a case says so. */
const me = vi.hoisted(() => ({ role: "member" }));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
      role: me.role,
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
let answers: (
  "taken" | "unstarted" | "refused" | "no engine" | "model" | "held"
)[];
/** The answers wait for it. */
let held: Promise<void> | null;
const sent: { text: string; attachments?: string[] }[] = [];
/** Stop is refused (409 busy). */
let stopRefused = false;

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
// The bar's messages that weren't sent: on this branch they stand in the list of other turns, under the waiting block.
const bar = () =>
  screen.queryByRole("list", { name: "Other turns for the agent" });
const button = (name: string) => screen.queryAllByRole("button", { name });
const gone = vi.fn();

beforeEach(() => {
  now = emptyTranscript();
  list = [];
  away = false;
  answers = ["taken"];
  stopRefused = false;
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
      // Stop is refused when a case asks for it (WEB-U-658's Stop case).
      if (typeof input === "string" && input.endsWith("/cancel") && stopRefused)
        return Response.json(
          { error: { code: "busy", message: "No.", retryable: false } },
          { status: 409 },
        );
      if (typeof input !== "string" || !input.endsWith("/messages"))
        return Response.json({ items: [] });
      const answer = answers[Math.min(sent.length, answers.length - 1)];
      sent.push(sentBody(init?.body) as (typeof sent)[number]);
      await (held ?? new Promise((resolve) => setTimeout(resolve, 10)));
      if (answer === "model")
        return Response.json(
          {
            error: {
              code: "model_settings_invalid",
              message: "No.",
              retryable: false,
              details: [
                { field: "local.reasoning", reason: "reasoning_invalid" },
              ],
            },
          },
          { status: 409 },
        );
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
          held: answer === "held",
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
  me.role = "member";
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

// WEB-U-658: Send again in the bar over the box sends a message that isn't the box's; what its person is writing there
// stays, with its files, whatever the answer (found by reading on 19 Dec 2026; the same in 18.5.0).

/** A run that goes, for a message the gateway holds for it (GW-I-129). */
const running = (): Transcript =>
  [
    frame(1, { type: "message.user", text: "Earlier work", attachments: [] }),
    frame(2, { type: "run.started", run_id: runId }),
    frame(3, { type: "step.started", step: 1, attempt: 1 }),
  ].reduce(apply, { ...emptyTranscript(), sandbox: "busy" as const });
const A = "A: the order for Mr Lim";
const B = "B, half written: the offer for Mrs Tan, 14 rooms";
/** A's place in the conversation, if it has one: it has none while it is in the bar. */
const onACard = () => cards().filter((card) => card.textContent?.includes(A));
async function attach() {
  fireEvent.change(document.querySelector('input[type="file"]')!, {
    target: { files: [new File(["plan"], "plan.pdf")] },
  });
  await settle();
}

// F176: refused as it was typed, a message had the link to the model; refused at Send again, only the words.
describe("WEB-U-803 a model at fault when a message is sent again", () => {
  it.each([
    ["in the bar", "run_failed"],
    ["on its card", "sandbox_failed"],
  ] as const)("%s: an administrator gets the way to it", async (_, reason) => {
    answers = ["model"];
    me.role = "admin";
    list = [record("8", A, { reason })];
    const stream = page();
    await stream();
    fireEvent.click(button("Send again")[0]!);
    await settle();
    await settle();
    const alert = screen
      .getAllByRole("alert")
      .find((each) => each.textContent?.includes("settings aren't valid"));
    expect(alert).toHaveTextContent("Check its allowed reasoning levels.");
    expect(alert).not.toHaveTextContent("ask an administrator");
    expect(
      within(alert!).getByRole("link", { name: "Open local" }),
    ).toHaveAttribute("href", "/settings/models/local");
  });
});

describe("WEB-U-658 Send again in the bar over the box leaves the box to its person", () => {
  it.each([
    ["goes", "taken"],
    ["is refused", "refused"],
    ["is held for a running run", "held"],
  ] as const)("A %s: B stays in the box, with its file", async (_, answer) => {
    answers = [answer];
    if (answer === "held") now = running();
    // A stands in the bar as not sent (its run failed); B is being written, with a file.
    list = [record("8", A, { reason: "run_failed" })];
    const stream = page();
    await stream();
    expect(onACard()).toHaveLength(0);
    expect(within(bar()!).getAllByRole("listitem")).toHaveLength(1);
    await attach();
    fireEvent.change(box(), { target: { value: B } });
    fireEvent.click(within(bar()!).getByRole("button", { name: "Send again" }));
    await settle();
    await settle();
    expect(sent).toEqual([{ text: A }]);
    expect(box()).toHaveValue(B);
    expect(button("Remove plan.pdf")).toHaveLength(1);
    if (answer === "refused") {
      // Refused: A stays where it is listed, the reason is said, and it is nowhere else.
      expect(gone).not.toHaveBeenCalled();
      expect(within(bar()!).getByText(A)).toBeVisible();
      expect(
        screen.getByText(/^The task was busy with another run\./),
      ).toBeVisible();
      expect(onACard()).toHaveLength(0);
    } else {
      // It went: the record that wasn't sent leaves the list.
      expect(gone).toHaveBeenCalledExactlyOnceWith("8");
    }
  });

  it.each([
    ["goes", "taken"],
    ["is held for a running run", "held"],
  ] as const)(
    "control: a message from the box that %s empties the box, as before",
    async (_, answer) => {
      answers = [answer];
      if (answer === "held") now = running();
      const stream = page();
      await stream();
      await attach();
      // During a run the box's button sends after it (GW-I-129).
      fireEvent.change(box(), { target: { value: A } });
      fireEvent.click(
        screen.getByRole("button", {
          name: answer === "held" ? "Send after this" : "Send",
        }),
      );
      await settle();
      expect(sent).toEqual([{ text: A, attachments: ["uploads/plan.pdf"] }]);
      expect(box()).toHaveValue("");
      expect(button("Remove plan.pdf")).toHaveLength(0);
    },
  );
});

/** The stream says what the gateway said about the run: a quota notice, the page's banner. */
const quota = (
  from: Transcript,
  code: "workspace_quota" | "state_quota",
): Transcript =>
  apply(from, {
    type: "error",
    code,
    message: "Private diagnostic",
    retryable: code === "workspace_quota",
  });
const OVER = "This workspace is over its storage quota.";
const STOPPED = "The run stopped: this task has saved more than it may.";
const alerts = () =>
  screen.queryAllByRole("alert").map((one) => one.textContent ?? "");

describe("WEB-U-658 the bar's message is known by its press, not by its words (review of 19 Dec 2026)", () => {
  it("held for a running run, it leaves the very same words in the box, with their file", async () => {
    answers = ["held"];
    now = running();
    list = [record("8", A, { reason: "run_failed" })];
    const stream = page();
    await stream();
    await attach();
    fireEvent.change(box(), { target: { value: A } });
    fireEvent.click(within(bar()!).getByRole("button", { name: "Send again" }));
    await settle();
    await settle();
    expect(sent).toEqual([{ text: A }]);
    expect(box()).toHaveValue(A);
    expect(button("Remove plan.pdf")).toHaveLength(1);
  });

  it("refused, its reason stands over the banner there was at the press, and a later banner wins", async () => {
    answers = ["refused"];
    now = quota({ ...emptyTranscript(), sandbox: "ready" }, "workspace_quota");
    list = [record("8", A, { reason: "run_failed" })];
    const stream = page();
    await stream();
    expect(alerts().join(" ")).toContain(OVER);
    fireEvent.click(within(bar()!).getByRole("button", { name: "Send again" }));
    await settle();
    await settle();
    expect(alerts().join(" ")).toMatch(/The task was busy with another run\./);
    expect(alerts().join(" ")).not.toContain(OVER);
    // Newer news: the gateway says something else about the task.
    await stream(quota(now, "state_quota"));
    expect(alerts().join(" ")).toContain(STOPPED);
    expect(alerts().join(" ")).not.toMatch(
      /The task was busy with another run\./,
    );
  });

  it("refused, its reason stays when a run starts and clears the banner: no banner is no newer news", async () => {
    answers = ["refused"];
    now = quota({ ...emptyTranscript(), sandbox: "ready" }, "workspace_quota");
    list = [record("8", A, { reason: "run_failed" })];
    const stream = page();
    await stream();
    fireEvent.click(within(bar()!).getByRole("button", { name: "Send again" }));
    await settle();
    await settle();
    expect(alerts().join(" ")).toMatch(/The task was busy with another run\./);
    // A run starts: the stream clears the banner.
    await stream(
      [
        frame(1, { type: "message.user", text: "Other work", attachments: [] }),
        frame(2, { type: "run.started", run_id: runId }),
      ].reduce(apply, now),
    );
    expect(now.banner).toBeNull();
    expect(alerts().join(" ")).toMatch(/The task was busy with another run\./);
    expect(alerts().join(" ")).not.toContain("Something went wrong");
  });

  it("a Stop that fails after the bar's message went reads as it did before the bar's change", async () => {
    // The same refused Stop, once with nothing sent from the bar: its words are the measure.
    const stopFails = async (fromBar: boolean) => {
      // During a run the gateway holds the bar's message for it (GW-I-129).
      answers = ["held"];
      stopRefused = true;
      now = running();
      list = fromBar ? [record("8", A, { reason: "run_failed" })] : [];
      const stream = page();
      await stream();
      if (fromBar) {
        fireEvent.click(
          within(bar()!).getByRole("button", { name: "Send again" }),
        );
        await settle();
        await settle();
        expect(sent.at(-1)).toEqual({ text: A });
      }
      fireEvent.click(screen.getByRole("button", { name: "Stop" }));
      await settle();
      await settle();
      const said = alerts();
      cleanup();
      await settle();
      return said;
    };
    const alone = await stopFails(false);
    const afterBar = await stopFails(true);
    expect(alone.length).toBeGreaterThan(0);
    expect(afterBar).toEqual(alone);
  });
});

// WEB-U-796 (F213): the message box's own message was refused first, so its card stood alone and a refused Stop said nothing.
it("WEB-U-796 a refused Stop is said beside the card of a message refused before it", async () => {
  answers = ["refused"];
  stopRefused = true;
  now = running();
  const stream = page();
  await stream();
  fireEvent.change(box(), { target: { value: A } });
  fireEvent.keyDown(box(), { key: "Enter" });
  await settle();
  await settle();
  const said =
    "“Stop” didn't go through, so the agent may still be working. Try again.";
  expect(sent).toEqual([{ text: A }]);
  expect(cards().some((card) => card.textContent?.includes("Not sent"))).toBe(
    true,
  );
  expect(screen.queryByText(said)).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  await settle();
  await settle();
  expect(screen.getByText(said)).toBeVisible();
  expect(cards().some((card) => card.textContent?.includes("Not sent"))).toBe(
    true,
  );
});

// The header goes on saying the run (decided on 25 Dec 2026), so its live region no longer tells the refusal: the card's
// alert is what a screen reader says, and nothing says it beside that.
it("WEB-U-638 a message refused while the agent works is announced once, by its card", async () => {
  answers = ["refused"];
  now = running();
  const stream = page();
  await stream();
  const header = () =>
    within(screen.getByRole("group", { name: "Run status" })).getByRole(
      "status",
    );
  const before = header().textContent;
  expect(before).toMatch(/^Working…/);
  fireEvent.change(box(), { target: { value: A } });
  fireEvent.keyDown(box(), { key: "Enter" });
  await settle();
  await settle();
  const alerts = screen.getAllByRole("alert");
  expect(alerts).toHaveLength(1);
  expect(alerts[0]).toHaveTextContent(/^Not sent\. ./);
  expect(cards().some((card) => card.contains(alerts[0]!))).toBe(true);
  expect(header().textContent).toBe(before);
  for (const region of screen.getAllByRole("status"))
    expect(region).not.toHaveTextContent("Not sent");
});

describe("WEB-U-658 the focus after the bar's message went", () => {
  /** Send again on A in the bar, with the box's caret or selection as its person left it; A goes. */
  async function goesWith(start: number, end: number) {
    answers = ["taken"];
    list = [record("8", A, { reason: "run_failed" })];
    const stream = page();
    await stream();
    fireEvent.change(box(), { target: { value: B } });
    box().setSelectionRange(start, end);
    const again = within(bar()!).getByRole("button", { name: "Send again" });
    again.focus();
    fireEvent.click(again);
    await settle();
    await settle();
    // The row went, and the box has the focus with B in it.
    expect(gone).toHaveBeenCalledExactlyOnceWith("8");
    expect(bar()).toBeNull();
    expect(document.activeElement).toBe(box());
    expect(box()).toHaveValue(B);
    return [box().selectionStart, box().selectionEnd];
  }

  it("keeps the caret where its person left it, in the middle of what is written", async () => {
    expect(await goesWith(10, 10)).toEqual([10, 10]);
  });

  it("puts the caret at the end of what was selected, with nothing selected any more", async () => {
    expect(await goesWith(0, 5)).toEqual([5, 5]);
  });
});
