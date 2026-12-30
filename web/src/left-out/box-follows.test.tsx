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
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import type { ParsedFrame } from "../protocol/validate";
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
import { forgetUnsent } from "../unsent/store";

vi.mock("../transcript/use-transcript", () => ({ useTranscript: vi.fn() }));
const held = vi.hoisted(() => ({ waiting: [] as unknown[] }));
vi.mock("../transcript/use-held", async (original) => ({
  ...(await original<typeof import("../transcript/use-held")>()),
  useHeldMessages: () => ({
    held: held.waiting,
    waiting: [],
    listed: null,
    dropped: [],
    notice: null,
    remove: vi.fn(),
    refresh: vi.fn(),
    gatewayAt: -1,
    unreadable: false,
  }),
}));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({ data: person }),
}));
type Sent = { method: string; path: string; body: Record<string, unknown> };
let sent: Sent[] = [];
/** What the gateway answers a change: the list as it is then, or a refusal's code. */
let answer: (sent: Sent) => unknown;
/** The task's record as the gateway has it, for a page that reads it again; null: such a read finds nothing new. */
let kept: Conversation | null = null;
/** The watchers that run. */
let watching: { id: string; command: string; started_at: string }[] = [];
vi.mock("../transcript/use-watchers", () => ({ useWatchers: () => watching }));
let files: number | null = null;
let client: QueryClient;
let state: Transcript;
let again: (() => void) | undefined;

/** The page as ConversationPage draws it: the task's record comes from the cache. */
function Page() {
  const record = useQuery({
    queryKey: ["conversation", conversationId],
    queryFn: () => api.conversation(conversationId),
    // As the page's own: read again when a change says so, and not before.
    staleTime: Infinity,
    retry: false,
    initialData: task,
  });
  return <LiveConversation conversation={record.data} />;
}

async function open(stories: readonly TurnStory[], record = task) {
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
  // The newest one is in, also where an earlier part is folded.
  await screen.findByText(stories.at(-1)!.text);
  return story;
}
/** Another frame comes to the open page. */
function comes(...frames: ParsedFrame[]) {
  state = frames.reduce<Transcript>(apply, state);
  act(() => again?.());
}
const box = () => screen.getByLabelText<HTMLTextAreaElement>("Message");
const goBack = (text: string) =>
  screen.findByRole("button", {
    name: `Go back to before this message: ${text}`,
  });
const question = () => screen.findByRole("dialog");
async function confirm(name = "Go back") {
  fireEvent.click(within(await question()).getByRole("button", { name }));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
}

beforeEach(() => {
  sent = [];
  files = null;
  kept = null;
  watching = [];
  held.waiting = [];
  answer = ({ body, path }) => ({
    left_out: path.endsWith("/bring-back")
      ? []
      : [{ from: body.from, through: body.last_seq }],
  });
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input, init) => {
      const request = new Request(
        new URL(input instanceof Request ? input.url : input, "http://x"),
        init,
      );
      const { pathname: path } = new URL(request.url);
      if (kept && path === `/api/v1/conversations/${conversationId}`)
        return Response.json(kept);
      if (!path.includes("/history/left-out"))
        return Response.json({ items: [], next: null, next_after: null });
      if (request.method === "GET")
        return Response.json({ messages: 1, files_changed: files });
      const one: Sent = {
        method: request.method,
        path,
        body: (await request.json()) as Record<string, unknown>,
      };
      sent.push(one);
      const said = answer(one);
      // The change was made or not: the browser never hears.
      if (said === LOST) throw new TypeError("Failed to fetch");
      return said && typeof said === "object" && "refusal" in said
        ? Response.json(
            {
              error: {
                code: said.refusal,
                message: "no",
                retryable: false,
              },
            },
            { status: 409 },
          )
        : Response.json(said);
    }),
  );
});
afterEach(() => {
  client.clear();
  client.unmount();
  leave();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** The page goes, and what stands in its box is given up first: the task's next page would have it back. */
function leave() {
  forgetUnsent();
  cleanup();
}

const LOST = "lost";
const fair: TurnStory[] = [
  { text: "Plan the fair" },
  { text: "Add a rain plan" },
  { text: "Now the safety page", failed: refused },
];

// WEB-U-904, found on 29 Dec 2026 by a reading: a message that is in the task again must not stand ready to send, too, and
// one that was gone back to stands there once.
describe("WEB-U-904 the box follows what is gone back to and brought back", () => {
  /** The third turn is left out by hand, with its text in the box; the first two stand before a kept one. */
  const four: TurnStory[] = [
    { text: "Plan the fair" },
    { text: "Add a rain plan" },
    { text: "Thank you" },
    { text: "Now the safety page", failed: refused },
  ];

  it("takes them out when bringing back was made and only its answer was lost", async () => {
    await open(fair);
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    expect(box()).toHaveValue("Now the safety page");
    answer = () => LOST;
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    await confirm("Bring back");
    // Nobody knows yet: the words stay as long as the part is out.
    expect(box()).toHaveValue("Now the safety page");
    comes({ type: "history.left_out.changed", left_out: [] });
    await waitFor(() => expect(box()).toHaveValue(""));
  });

  it("takes out the words of both when two were gone back to in a row", async () => {
    await open([
      { text: "Plan the fair" },
      { text: "Add a rain plan", stopped: true },
      { text: "Now the safety page", failed: refused },
    ]);
    fireEvent.change(box(), { target: { value: "Typed" } });
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    fireEvent.click(await goBack("Add a rain plan"));
    await confirm();
    expect(box()).toHaveValue(
      "Add a rain plan\n\nNow the safety page\n\nTyped",
    );
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    await confirm("Bring back");
    expect(box()).toHaveValue("Typed");
  });

  it("puts them there once when the change is heard before a second press's answer", async () => {
    const all = turns(four);
    // Another fold stands already, so its code is there and the new one shows at once.
    const early = { from: all.at[1]!, through: all.at[2]! - 1 };
    const story = await open(four, { ...task, left_out: [early] });
    await screen.findByRole("button", { name: "Bring back" });
    const late = { from: story.at[3]!, through: story.last };
    answer = () => LOST;
    fireEvent.click(await goBack("Now the safety page"));
    const asked = await question();
    fireEvent.click(within(asked).getByRole("button", { name: "Go back" }));
    await within(asked).findByRole("alert");
    answer = () => {
      comes({
        type: "history.left_out.changed",
        left_out: [early, late],
      });
      return { left_out: [early, late] };
    };
    fireEvent.click(within(asked).getByRole("button", { name: "Go back" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(box()).toHaveValue("Now the safety page");
  });
});

// WEB-U-916, found on 30 Dec 2026 by a review: a change that ended at the same event and held the point was taken for this
// page's own, so another message's words came into the box, or words came for another tab's change.
describe("WEB-U-916 only the very change this page asked for is heard of later", () => {
  const four: TurnStory[] = [
    { text: "Plan the fair" },
    { text: "Thank you" },
    { text: "Add a rain plan", stopped: true },
    { text: "Now the safety page", failed: refused },
  ];
  /** The first turn is out already, so the fold's code is there and a new fold shows at once. */
  const all = turns(four);
  const early = { from: all.at[0]!, through: all.at[1]! - 1 };
  const wider = { from: all.at[2]!, through: all.last };
  const own = { from: all.at[3]!, through: all.last };
  const parts = (...left_out: (typeof early)[]) =>
    comes({ type: "history.left_out.changed", left_out });

  /** Going back before the last message gets no answer; the question stays open. */
  async function unanswered(first = early) {
    await open(four, { ...task, left_out: [first] });
    await screen.findByRole("button", { name: "Bring back" });
    answer = () => LOST;
    fireEvent.click(await goBack("Now the safety page"));
    const asked = await question();
    fireEvent.click(within(asked).getByRole("button", { name: "Go back" }));
    await within(asked).findByRole("alert");
    return asked;
  }
  const cancel = async (asked: HTMLElement) => {
    fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  };
  const folds = (count: number) =>
    waitFor(() =>
      expect(
        screen.getAllByRole("button", { name: "Bring back" }),
      ).toHaveLength(count),
    );

  it("puts the words of the point that was gone back to there, not those of an earlier question", async () => {
    await cancel(await unanswered());
    answer = () => {
      // The page hears of the change before its answer.
      parts(early, wider);
      return { left_out: [early, wider] };
    };
    fireEvent.click(await goBack("Add a rain plan"));
    await confirm();
    expect(box()).toHaveValue("Add a rain plan");
    expect(
      screen.getByText(
        "2 messages left out. The agent goes on from before them.",
      ),
    ).toBeInTheDocument();
  });

  it("puts nothing there for another tab's wider change, with the question open or closed", async () => {
    for (const closed of [false, true]) {
      const asked = await unanswered();
      if (closed) await cancel(asked);
      fireEvent.change(box(), { target: { value: "Typed" } });
      parts(early, wider);
      await folds(2);
      await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
      expect(box()).toHaveValue("Typed");
      leave();
    }
  });

  it("leaves the box as it was when a wider change is made while the answer is lost", async () => {
    await open(four, { ...task, left_out: [early] });
    await folds(1);
    fireEvent.change(box(), { target: { value: "Typed" } });
    answer = () => {
      parts(early, wider);
      return LOST;
    };
    fireEvent.click(await goBack("Now the safety page"));
    fireEvent.click(
      within(await question()).getByRole("button", { name: "Go back" }),
    );
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(box()).toHaveValue("Typed");
  });

  it("still hears its own change where it became one with the part before it", async () => {
    // Nothing the person sent lies between: the gateway makes one part of the two.
    const before = { from: all.at[2]!, through: all.at[3]! - 1 };
    await cancel(await unanswered(before));
    parts({ from: before.from, through: all.last });
    await waitFor(() => expect(box()).toHaveValue("Now the safety page"));
  });

  it("takes no change for its own that begins with the part before it, where a message lies between", async () => {
    await cancel(await unanswered());
    fireEvent.change(box(), { target: { value: "Typed" } });
    // "Thank you" stands between the two: going back before the last message leaves it in, so this is another change.
    parts({ from: early.from, through: all.last });
    await waitFor(() => expect(screen.queryByText("Thank you")).toBeNull());
    await folds(1);
    expect(box()).toHaveValue("Typed");
  });

  it("still hears its own change when another point is asked for before it is known", async () => {
    await cancel(await unanswered());
    // It had been made: the gateway refuses the next one, and the task's record tells the page.
    answer = () => {
      kept = { ...task, left_out: [early, own] };
      return { refusal: "history_changed" };
    };
    fireEvent.click(await goBack("Add a rain plan"));
    fireEvent.click(
      within(await question()).getByRole("button", { name: "Go back" }),
    );
    await waitFor(() => expect(box()).toHaveValue("Now the safety page"));
  });
});
