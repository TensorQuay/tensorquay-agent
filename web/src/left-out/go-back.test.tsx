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
import { me, person, task } from "../test/going-back";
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
const goOn = (text: string) =>
  screen.findByRole("button", { name: `Continue from here: ${text}` });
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

describe("WEB-U-755 where a person can go on from, and why not", () => {
  it("offers it under each finished turn that has something after it, by its own name", async () => {
    await open([
      { text: "First" },
      { text: "Second", stopped: true },
      { text: "Third" },
    ]);
    expect(await goOn("First")).toBeEnabled();
    expect(await goBack("Second")).toBeEnabled();
    // Nothing comes after the newest good answer.
    expect(
      screen.queryByRole("button", { name: /Continue from here: Third/ }),
    ).toBeNull();
    expect(
      screen.queryByRole("button", { name: /Go back.*(First|Third)/ }),
    ).toBeNull();
  });

  it("says to stop the agent first while it works, and does nothing", async () => {
    const story = await open([{ text: "First" }, { text: "Second" }]);
    const next = turns([{ text: "Third" }], story.last + 1).frames;
    comes(...next.slice(0, 2));
    const button = await screen.findByRole("button", {
      name: "Continue from here: First. Stop the agent first",
    });
    expect(button).toHaveAttribute("aria-disabled", "true");
    fireEvent.click(button);
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("says that a message waits, though nothing runs", async () => {
    held.waiting = [
      {
        id: "9",
        text: "Later",
        attachments: [],
        state: "held",
        author: { id: me, email: person.email },
        created_at: "2026-01-01T00:00:00Z",
      },
    ];
    await open([{ text: "First" }, { text: "Second" }]);
    expect(
      await screen.findByRole("button", {
        name: "Continue from here: First. A message is waiting: take it back first",
      }),
    ).toHaveAttribute("aria-disabled", "true");
  });

  it("says that the last message has no answer yet, though nothing works", async () => {
    const story = await open([{ text: "First" }, { text: "Second" }]);
    // Its sandbox was lost right behind the message: no run follows.
    comes(turns([{ text: "Third" }], story.last + 1).frames[0]!);
    const button = await screen.findByRole("button", {
      name: "Continue from here: First. The last message has no answer yet: send any message first",
    });
    expect(button).toHaveAttribute("aria-disabled", "true");
  });

  // Waits for the Product Owner's third answer.
  it("isn't possible before a lead's helpers were started, nor on a helper's own task", async () => {
    const lead: TurnStory[] = [
      { text: "What to compare" },
      {
        text: "Get helpers",
        calls: [{ name: "start_member", arguments: { role: "ash" } }],
      },
      { text: "Make a table" },
    ];
    // While its team runs, the task's record always names it (GW-I-205); without one the gateway decides (WEB-U-888).
    await open(lead, {
      ...task,
      team: { role: "lead", state: "running" } as Conversation["team"],
    });
    expect(
      await screen.findByRole("button", {
        name: "Continue from here: What to compare. Not possible here: the helpers were started after this",
      }),
    ).toHaveAttribute("aria-disabled", "true");
    expect(await goOn("Get helpers")).not.toHaveAttribute("aria-disabled");
  });

  it("is possible before them once their team has ended, and the question names them", async () => {
    await open(
      [
        { text: "What to compare" },
        {
          text: "Get helpers",
          calls: [{ name: "start_member", arguments: { role: "ash" } }],
        },
      ],
      {
        ...task,
        team: { role: "lead", state: "ended" } as Conversation["team"],
      },
    );
    fireEvent.click(await goOn("What to compare"));
    expect(
      await screen.findByText(
        "The agent also forgets the helpers it had. What they did stays.",
      ),
    ).toBeVisible();
  });

  it("isn't possible on a helper's own task", async () => {
    await open([{ text: "First" }, { text: "Second" }], {
      ...task,
      team: { role: "member", state: "running" } as Conversation["team"],
    });
    expect(
      await screen.findByRole("button", {
        name: "Continue from here: First. Not possible on a helper’s task",
      }),
    ).toHaveAttribute("aria-disabled", "true");
  });
});

describe("WEB-U-736 the question before it", () => {
  it("says how many messages the agent forgets, and that they can come back", async () => {
    await open([{ text: "First" }, { text: "Second" }, { text: "Third" }]);
    const pressed = await goOn("First");
    // As a press in a browser does; fireEvent alone moves no focus.
    pressed.focus();
    fireEvent.click(pressed);
    const asked = await question();
    expect(asked).toHaveAccessibleName("Continue from here?");
    expect(asked).toHaveTextContent(
      "The agent goes on from this answer and forgets the 2 messages after it. You can bring them back.",
    );
    expect(asked).toHaveTextContent(
      "Files, and anything the agent did outside this task, stay as they are.",
    );
    // Each line says something: a turn that read nothing has none for it.
    for (const line of within(asked).getAllByRole("listitem"))
      expect(line).not.toBeEmptyDOMElement();
    expect(sent).toEqual([]);
    fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toEqual([]);
    expect(await goOn("First")).toHaveFocus();
  });

  it("gives the number of files that changed since then only when the gateway knows it", async () => {
    files = 2;
    await open([{ text: "First" }, { text: "Second" }]);
    fireEvent.click(await goOn("First"));
    expect(
      await screen.findByText("2 files changed since then."),
    ).toBeVisible();
    // A command can have sent something too, and no list knows it.
    expect(
      screen.getByText(
        "Files, and anything the agent did outside this task, stay as they are.",
      ),
    ).toBeVisible();
  });

  it("names what stays: posts, saved notes, and what it is told not to open again", async () => {
    await open([
      { text: "First" },
      {
        text: "Second",
        calls: [
          { name: "channel_post", arguments: { text: "hello" } },
          {
            name: "write_file",
            arguments: { path: ".memory/fair.md", content: "x" },
          },
        ],
      },
      {
        text: "Third",
        calls: [
          {
            name: "read_file",
            arguments: { path: "letters/letter-4.txt" },
          },
        ],
        failed: refused,
      },
    ]);
    fireEvent.click(await goBack("Third"));
    const one = await question();
    expect(one).toHaveTextContent(
      "The agent is told not to open letters/letter-4.txt again unless you ask for it.",
    );
    // Nothing was posted or saved after that point.
    expect(one).not.toHaveTextContent("posted");
    fireEvent.click(within(one).getByRole("button", { name: "Cancel" }));
    fireEvent.click(await goOn("First"));
    const all = await question();
    expect(all).toHaveTextContent(
      "What the agent posted in channels or sent to other tasks stays.",
    );
    expect(all).toHaveTextContent(
      "The agent goes on reading the notes it saved: fair.md.",
    );
  });

  it("names the connectors the agent used there, also where the answer didn't come in time", async () => {
    await open([
      { text: "First" },
      {
        text: "Write to them",
        calls: [
          { name: "mcp.mail.send", arguments: { to: "them" } },
          { name: "mcp.mail.search.all", arguments: {} },
          {
            name: "mcp.shop.order",
            arguments: {},
            error: "connector_timeout: no answer",
          },
          {
            name: "mcp.notes.add",
            arguments: {},
            error: "connector_not_allowed: no",
          },
        ],
      },
    ]);
    fireEvent.click(await goOn("First"));
    const asked = await question();
    expect(asked).toHaveTextContent(
      "The agent used these connectors: mail, shop. What it did there stays, and the agent forgets that it did it.",
    );
    // That one was never let through, so nothing was done there.
    expect(asked).not.toHaveTextContent("notes");
  });

  it("says nothing of connectors that were used only before the point", async () => {
    await open([
      {
        text: "First",
        calls: [{ name: "mcp.mail.send", arguments: {} }],
      },
      { text: "Second" },
    ]);
    fireEvent.click(await goOn("First"));
    expect(await question()).not.toHaveTextContent("connectors");
  });

  it("names the watchers the agent started there, which it forgets while they go on", async () => {
    // The first turn begins at midnight, the second about a second later.
    watching = [
      {
        id: "w1",
        command: "tail -f chat.log",
        started_at: "2026-01-01T00:00:00.500Z",
      },
      {
        id: "w2",
        command: "inotifywait -m uploads",
        started_at: "2026-01-01T00:10:00Z",
      },
    ];
    await open([{ text: "First" }, { text: "Second" }]);
    fireEvent.click(await goOn("First"));
    const asked = await question();
    expect(asked).toHaveTextContent("2 watchers keep running.");
    expect(asked).toHaveTextContent(
      "The agent forgets that it started: inotifywait -m uploads.",
    );
  });

  it("names everything that was read before each refusal, and a command's output", async () => {
    const letter = {
      name: "read_file",
      arguments: { path: "letters/letter-4.txt" },
    };
    await open([
      { text: "How many letters" },
      { text: "Sum them up", calls: [letter], failed: refused },
      { text: "Try again", failed: refused },
      {
        text: "With a command",
        calls: [{ name: "shell", arguments: { command: "cat letters/*" } }],
        failed: refused,
      },
    ]);
    const told =
      "The agent is told not to open letters/letter-4.txt, a command’s output again unless you ask for it.";
    for (const button of [
      await goBack("With a command"),
      await goOn("How many letters"),
    ]) {
      fireEvent.click(button);
      const asked = await question();
      expect(asked).toHaveTextContent(told);
      // The command's own words may be the very ones that were refused.
      expect(asked).not.toHaveTextContent("cat letters");
      fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
    }
  });

  it("names the answers that will be left out", async () => {
    await open([{ text: "First" }, { text: "Second" }, { text: "Third" }]);
    fireEvent.click(await goOn("First"));
    expect(await question()).toHaveTextContent(
      "These answers are left out: “Second”, “Third”.",
    );
  });

  it("stays open and changes nothing when something new has happened, and asks anew", async () => {
    const story = await open([{ text: "First" }, { text: "Second" }]);
    fireEvent.click(await goOn("First"));
    const asked = await question();
    const next = turns([{ text: "Third" }], story.last + 1);
    comes(...next.frames);
    answer = () => ({ refusal: "history_changed", status: 409 });
    const press = () =>
      fireEvent.click(
        within(asked).getByRole("button", { name: "Continue from here" }),
      );
    press();
    expect(await within(asked).findByRole("alert")).toHaveTextContent(
      "Something new has happened in this task, so nothing was changed. Look at it, then try again.",
    );
    // What the person had seen as they pressed, never what came behind the question.
    expect(sent[0]?.body).toMatchObject({ last_seq: story.last, left_out: [] });
    expect(asked).toHaveTextContent("forgets the 2 messages after it");
    answer = ({ body }) => ({
      left_out: [{ from: body.from, through: body.last_seq }],
    });
    press();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent[1]?.body).toMatchObject({ last_seq: next.last });
  });

  it("reads the task again when it is refused for another tab's change that it never heard of", async () => {
    const story = await open([
      { text: "First" },
      { text: "Second" },
      { text: "Third" },
    ]);
    const other = [{ from: story.at[2]!, through: story.last }];
    kept = { ...task, left_out: other };
    fireEvent.click(await goOn("First"));
    const asked = await question();
    answer = () => ({ refusal: "history_changed", status: 409 });
    const press = () =>
      fireEvent.click(
        within(asked).getByRole("button", { name: "Continue from here" }),
      );
    press();
    // Behind the open question, which hides the page from a screen reader.
    await screen.findByRole("region", { name: "Left out", hidden: true });
    answer = ({ body }) => ({
      left_out: [{ from: body.from, through: body.last_seq }],
    });
    press();
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent[1]?.body).toMatchObject({ left_out: other });
  });

  it("says what to do when the last message has no answer yet", async () => {
    await open([{ text: "First" }, { text: "Second" }]);
    fireEvent.click(await goOn("First"));
    const asked = await question();
    answer = () => ({ refusal: "message_unanswered", status: 409 });
    fireEvent.click(
      within(asked).getByRole("button", { name: "Continue from here" }),
    );
    expect(await within(asked).findByRole("alert")).toHaveTextContent(
      "The last message has no answer yet. Send any message so that the agent goes on, then try again.",
    );
  });
});

describe("WEB-U-738 the person's words go back into the box", () => {
  it("puts the text before what is there, folds the message, and the header no longer says Failed", async () => {
    const story = await open(fair);
    fireEvent.change(box(), { target: { value: "Something typed" } });
    fireEvent.click(await goBack("Now the safety page"));
    expect(await question()).toHaveTextContent(
      "Your text goes back into the box.",
    );
    await confirm();
    expect(sent).toEqual([
      {
        method: "PUT",
        path: `/api/v1/conversations/${conversationId}/history/left-out`,
        body: { from: story.at[2], last_seq: story.last, left_out: [] },
      },
    ]);
    expect(box()).toHaveValue("Now the safety page\n\nSomething typed");
    expect(
      await screen.findByRole("region", { name: "Left out" }),
    ).toHaveTextContent("1 message left out");
    expect(screen.getByLabelText("Run status")).not.toHaveTextContent("Failed");
  });

  it("brings the message's files back beside its text", async () => {
    await open([
      { text: "First" },
      {
        text: "What is on this photo",
        attachments: ["uploads/photo.jpg"],
        failed: refused,
      },
    ]);
    fireEvent.click(await goBack("What is on this photo"));
    expect(await question()).toHaveTextContent(
      "Your text and its files go back into the box.",
    );
    await confirm();
    expect(box()).toHaveValue("What is on this photo");
    expect(
      await screen.findByRole("button", { name: /Remove photo\.jpg/ }),
    ).toBeVisible();
  });

  it("puts nothing there for a watcher's message, nor for a point after an answer", async () => {
    await open([
      { text: "First" },
      {
        text: "New mail",
        origin: { kind: "watcher", watcher: "w1" },
        failed: refused,
      },
    ]);
    const buttons = await screen.findAllByRole("button", {
      name: /^Go back to before this message/,
    });
    fireEvent.click(buttons[0]!);
    expect(await question()).not.toHaveTextContent("into the box");
    await confirm();
    expect(box()).toHaveValue("");
  });

  it("takes the text out again when the part is brought back, unless it was changed", async () => {
    for (const changed of [false, true]) {
      await open(fair);
      fireEvent.change(box(), { target: { value: "Typed" } });
      fireEvent.click(await goBack("Now the safety page"));
      await confirm();
      if (changed)
        fireEvent.change(box(), { target: { value: "Other words" } });
      fireEvent.click(
        await screen.findByRole("button", { name: "Bring back" }),
      );
      await confirm("Bring back");
      expect(box()).toHaveValue(changed ? "Other words" : "Typed");
      leave();
    }
  });
});

describe("WEB-U-738 no words of the person are lost on the way", () => {
  /** The third turn is left out by hand, with its text in the box; the first two stand before a kept one. */
  const four: TurnStory[] = [
    { text: "Plan the fair" },
    { text: "Add a rain plan" },
    { text: "Thank you" },
    { text: "Now the safety page", failed: refused },
  ];

  it("keeps a later part's words in the box when an earlier part is brought back", async () => {
    const all = turns(four);
    const early = { from: all.at[1]!, through: all.at[2]! - 1 };
    const story = await open(four, { ...task, left_out: [early] });
    const late = { from: story.at[3]!, through: story.last };
    answer = ({ path }) => ({
      left_out: path.endsWith("/bring-back") ? [late] : [early, late],
    });
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    expect(box()).toHaveValue("Now the safety page");
    const [first] = await screen.findAllByRole("button", {
      name: "Bring back",
    });
    fireEvent.click(first!);
    await waitFor(() =>
      expect(
        screen.getAllByRole("button", { name: "Bring back" }),
      ).toHaveLength(1),
    );
    expect(box()).toHaveValue("Now the safety page");
  });

  it("takes them out with the part they became one with", async () => {
    await open(fair);
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    // Going further back takes that part in, and has no words of its own.
    fireEvent.click(await goOn("Plan the fair"));
    await confirm("Continue from here");
    expect(box()).toHaveValue("Now the safety page");
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    await confirm("Bring back");
    expect(box()).toHaveValue("");
  });

  it("puts them back also when the gateway's answer was lost and the change comes later", async () => {
    for (const closed of [false, true]) {
      const story = await open(fair);
      answer = () => LOST;
      fireEvent.click(await goBack("Now the safety page"));
      const asked = await question();
      fireEvent.click(within(asked).getByRole("button", { name: "Go back" }));
      await within(asked).findByRole("alert");
      expect(box()).toHaveValue("");
      if (closed)
        fireEvent.click(within(asked).getByRole("button", { name: "Cancel" }));
      comes({
        type: "history.left_out.changed",
        left_out: [{ from: story.at[2]!, through: story.last }],
      });
      await waitFor(() => expect(box()).toHaveValue("Now the safety page"));
      expect(screen.queryByRole("dialog")).toBeNull();
      expect(
        screen.getByText(
          "1 message left out. The agent goes on from before it.",
        ),
      ).toBeInTheDocument();
      leave();
    }
  });

  it("puts them back when the change was heard of before its answer was lost", async () => {
    const story = await open(fair);
    answer = () => {
      comes({
        type: "history.left_out.changed",
        left_out: [{ from: story.at[2]!, through: story.last }],
      });
      return LOST;
    };
    fireEvent.click(await goBack("Now the safety page"));
    fireEvent.click(
      within(await question()).getByRole("button", { name: "Go back" }),
    );
    await waitFor(() => expect(box()).toHaveValue("Now the safety page"));
    expect(screen.queryByRole("dialog")).toBeNull();
  });

  it("puts nothing into the box for another tab's change", async () => {
    const story = await open(fair);
    fireEvent.click(await goBack("Now the safety page"));
    await question();
    comes({
      type: "history.left_out.changed",
      left_out: [{ from: story.at[1]!, through: story.last }],
    });
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(box()).toHaveValue("");
  });
});

// The gateway's word on a task's last run leaves out what its person left out (GW-I-120): the page asks for it again, so
// the task list doesn't go on saying Failed.
describe("WEB-U-737 the task list after a change", () => {
  it("is read again once something is left out, here or in another tab", async () => {
    const story = await open(fair);
    const read = vi.spyOn(client, "invalidateQueries");
    const asked = () =>
      read.mock.calls.filter(
        ([filter]) =>
          JSON.stringify(filter?.queryKey) ===
          JSON.stringify(["conversations"]),
      ).length;
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    expect(asked()).toBe(1);
    comes({
      type: "history.left_out.changed",
      left_out: [{ from: story.at[1]!, through: story.last }],
    });
    await waitFor(() => expect(asked()).toBe(2));
  });
});

describe("WEB-U-739 refusals in a row", () => {
  const twice: TurnStory[] = [
    { text: "Good" },
    { text: "Bad words", failed: refused },
    { text: "Bad words again", failed: refused },
  ];

  it("goes back before the first of them, with the newest one's text", async () => {
    const story = await open(twice);
    fireEvent.click(await goBack("Bad words again"));
    expect(await question()).toHaveTextContent(
      "The agent forgets the last 2 messages.",
    );
    await confirm();
    expect(sent[0]?.body.from).toBe(story.at[1]);
    expect(box()).toHaveValue("Bad words again");
  });

  it("leaves out only the message itself after another kind of failure", async () => {
    const story = await open([
      { text: "Good" },
      { text: "One", failed: refused },
      { text: "Two", failed: { failure: "passing", reason: "http 503" } },
    ]);
    fireEvent.click(await goBack("Two"));
    await confirm();
    expect(sent[0]?.body.from).toBe(story.at[2]);
  });

  it("names what was just read as the likely cause, and promises nothing", async () => {
    await open([
      { text: "How many letters" },
      {
        text: "Sum them up",
        calls: [
          { name: "read_file", arguments: { path: "letters/letter-4.txt" } },
        ],
        failed: refused,
      },
    ]);
    expect(
      await screen.findByText(
        /The agent had just read letters\/letter-4\.txt, so the cause is probably in there\./,
      ),
    ).toBeVisible();
  });

  it("advises to go further back when it is refused again", async () => {
    const all = turns(twice.slice(0, 2));
    await open(twice, {
      ...task,
      left_out: [{ from: all.at[1]!, through: all.last }],
    });
    expect(
      await screen.findByText(
        /Refused again\. The words it minds may stand earlier: go back further\./,
      ),
    ).toBeVisible();
  });
});

describe("WEB-U-739 what helps after a refusal", () => {
  const letter = {
    name: "read_file",
    arguments: { path: "letters/letter-4.txt" },
  };

  it("goes one answer further back once it is refused again, and says which answers go", async () => {
    const stories: TurnStory[] = [
      { text: "Earlier" },
      { text: "Good" },
      { text: "Bad words", failed: refused },
      { text: "Other words", failed: refused },
    ];
    const all = turns(stories);
    const story = await open(stories, {
      ...task,
      left_out: [{ from: all.at[2]!, through: all.at[3]! - 1 }],
    });
    fireEvent.click(
      await screen.findByRole("button", {
        name: "Go back further: Other words",
      }),
    );
    const asked = await question();
    expect(asked).toHaveAccessibleName("Go back further?");
    expect(asked).toHaveTextContent("The agent forgets the last 2 messages.");
    expect(asked).toHaveTextContent("These answers are left out: “Good”.");
    await confirm();
    expect(sent[0]?.body.from).toBe(story.at[1]);
    expect(box()).toHaveValue("Other words");
  });

  it("offers no further point where nothing earlier is in", async () => {
    const stories: TurnStory[] = [
      { text: "Bad words", failed: refused },
      { text: "Other words", failed: refused },
    ];
    const all = turns(stories);
    const story = await open(stories, {
      ...task,
      left_out: [{ from: 1, through: all.at[1]! - 1 }],
    });
    fireEvent.click(await goBack("Other words"));
    await confirm();
    expect(sent[0]?.body.from).toBe(story.at[1]);
  });

  it("doesn't speak of a message of the person's where there is none", async () => {
    await open([
      { text: "First" },
      {
        text: "New mail",
        origin: { kind: "watcher", watcher: "w1" },
        calls: [letter],
        failed: refused,
      },
    ]);
    const advice = await screen.findByText(
      /The agent had just read letters\/letter-4\.txt, so the cause is probably in there\. Go back to leave it out, or choose another model\./,
    );
    expect(advice).not.toHaveTextContent("send your message again");
  });
});

describe("WEB-U-740 focus, and one announcement", () => {
  it("goes to the box, and says once what was left out", async () => {
    await open(fair);
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    await waitFor(() => expect(box()).toHaveFocus());
    expect(
      screen.getAllByText(
        "1 message left out. The agent goes on from before it.",
      ),
    ).toHaveLength(1);
  });

  it("goes to the first turn that came back", async () => {
    const story = await open([{ text: "First" }, { text: "Second" }]);
    fireEvent.click(await goOn("First"));
    await confirm("Continue from here");
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    await waitFor(() =>
      expect(
        document.querySelector(`[data-turn="user-${story.at[1]}"]`),
      ).toHaveFocus(),
    );
    expect(sent.at(-1)).toEqual({
      method: "POST",
      path: `/api/v1/conversations/${conversationId}/history/left-out/bring-back`,
      body: {
        from: story.at[1],
        last_seq: story.last,
        left_out: [{ from: story.at[1], through: story.last }],
      },
    });
    expect(
      screen.getByText(
        "1 message brought back. The agent sees it again from your next message.",
      ),
    ).toBeInTheDocument();
  });

  it("asks first before a refused message comes back", async () => {
    await open(fair);
    fireEvent.click(await goBack("Now the safety page"));
    await confirm();
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    expect(await question()).toHaveTextContent(
      "The provider refused it. With it back, your next message may be refused too.",
    );
    expect(sent).toHaveLength(1);
    await confirm("Bring back");
    expect(sent).toHaveLength(2);
  });

  it("says why a part can't come back now, where it was pressed", async () => {
    await open([{ text: "First" }, { text: "Second" }]);
    fireEvent.click(await goOn("First"));
    await confirm("Continue from here");
    answer = () => ({ refusal: "run_active", status: 409 });
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The agent is working. Stop it first.",
    );
  });

  it("folds in a second tab, whose open question then closes", async () => {
    const story = await open([
      { text: "First" },
      { text: "Second" },
      { text: "Third" },
    ]);
    fireEvent.click(await goOn("Second"));
    await question();
    comes({
      type: "history.left_out.changed",
      left_out: [{ from: story.at[1]!, through: story.last }],
    });
    expect(
      await screen.findByRole("region", { name: "Left out" }),
    ).toHaveTextContent("2 messages left out");
    await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
    expect(sent).toEqual([]);
  });
});

describe("WEB-U-756 a choice that can't be read any more", () => {
  it("says so and brings everything back in one press", async () => {
    const story = await open([
      { text: "First" },
      {
        text: "Second",
        failed: {
          code: "left_out_unreadable",
          failure: "action_needed",
          reason: "what was left out of this task can't be read",
        },
      },
    ]);
    expect(
      await screen.findByText(
        /What you left out of this task can't be read any more\./,
      ),
    ).toBeVisible();
    fireEvent.click(await screen.findByRole("button", { name: "Bring back" }));
    await waitFor(() => expect(sent).toHaveLength(1));
    expect(sent[0]).toMatchObject({
      method: "POST",
      body: { last_seq: story.last, left_out: [] },
    });
    expect(sent[0]?.body).not.toHaveProperty("from");
    expect(
      await screen.findByText("Everything is back. Send your message again."),
    ).toBeInTheDocument();
  });
});
