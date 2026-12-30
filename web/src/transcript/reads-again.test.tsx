import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen } from "@testing-library/react";
import {
  afterEach,
  beforeAll,
  beforeEach,
  describe,
  expect,
  it,
  vi,
} from "vitest";

import { emptyTranscript } from "./reducer";
import { useHeldMessages } from "./use-held";
import { useWatchers } from "./use-watchers";

// WEB-U-641: the task page's two reads that fail without a word. A passing fault left the Watching bar (with Stop
// watchers) and the messages waiting to go out of the page until something changed again. The requests are the page's
// own, down to the browser's fetch.
const TASK = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6c";
const OTHER = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6d";

function Watching({ task = TASK, change }: { task?: string; change: number }) {
  const watchers = useWatchers(task, `${change}:ready`, true);
  return <p>{watchers.map((watcher) => watcher.command).join(",")}</p>;
}
function Waiting({ task = TASK, change }: { task?: string; change: number }) {
  const { held } = useHeldMessages(
    task,
    { ...emptyTranscript(), heldVersion: change },
    true,
  );
  return <p>{held.map((message) => message.text).join(",")}</p>;
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
const refusal = (status: number, code: string) =>
  json(status, { error: { code, message: code, retryable: status >= 500 } });
const watching = (command: string) => ({
  watchers: [{ id: "w1", command, started_at: "2026-12-12T10:00:00Z" }],
});
const waiting = (text: string) => ({
  items: [
    {
      id: "0195d8c0-0000-7000-8000-000000000001",
      text,
      attachments: [],
      author: {
        id: "0195d8c0-0000-7000-8000-000000000002",
        email: "me@example.invalid",
      },
      created_at: "2026-09-29T06:00:00Z",
      state: "held",
    },
  ],
});

type Answer = (signal: AbortSignal) => Promise<Response>;
const answers =
  (make: () => Response): Answer =>
  () =>
    Promise.resolve(make());
const cut: Answer = () => Promise.reject(new TypeError("Failed to fetch"));
const never: Answer = (signal) =>
  new Promise((_, reject) => {
    signal.addEventListener("abort", () =>
      reject(new DOMException("aborted", "AbortError")),
    );
  });
const unavailable = answers(() => refusal(503, "store_unavailable"));

/** What the next reads get, in turn; after those, `then`. */
let next: Answer[];
let then: Answer;
/** When each read was asked for, in seconds after the page opened. */
let asked: number[];

// How an answer is checked loads with the first read (WEB-U-472): here before the clock is held.
beforeAll(async () => {
  await import("../protocol/generated/validators.watchers");
  await import("../protocol/generated/validators.queued-messages");
});
beforeEach(() => {
  vi.useFakeTimers();
  const opened = Date.now();
  next = [];
  asked = [];
  vi.stubGlobal("fetch", (_url: string, init: RequestInit) => {
    asked.push(Math.round((Date.now() - opened) / 1000));
    const answer = next.shift() ?? then;
    return new Promise((resolve) => setTimeout(resolve, 20)).then(() =>
      answer(init.signal as AbortSignal),
    );
  });
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
  vi.unstubAllGlobals();
});
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));

describe.each([
  ["the running watchers", Watching, watching],
  ["the messages waiting to go", Waiting, waiting],
])("WEB-U-641 %s", (_, Shown, body) => {
  const good = (words: string) => answers(() => json(200, body(words)));
  function open() {
    const cache = new QueryClient();
    const at = (change: number, task?: string) => (
      <QueryClientProvider client={cache}>
        <Shown change={change} {...(task ? { task } : {})} />
      </QueryClientProvider>
    );
    const page = render(at(0));
    return (change: number, task?: string) => page.rerender(at(change, task));
  }

  it.each([
    ["the connection is cut", cut],
    ["the gateway is unavailable for a moment", unavailable],
    ["no answer comes within 10 s", never],
  ])("are read again by themselves when %s", async (_fault, fault) => {
    next = [fault];
    then = good("first");
    open();
    await pass(12_000);
    expect(screen.getByText("first")).toBeVisible();
    expect(asked).toHaveLength(2);
  });

  it("are tried four times more, waiting longer each time", async () => {
    then = unavailable;
    open();
    await pass(300_000);
    expect(asked).toEqual([0, 1, 3, 7, 15]);
  });

  it.each([
    ["404", answers(() => refusal(404, "not_found"))],
    ["429", answers(() => refusal(429, "rate_limited"))],
    ["an answer it can't read", answers(() => json(200, { items: "none" }))],
  ])("are never asked for again by themselves after %s", async (_, fault) => {
    then = fault;
    open();
    await pass(120_000);
    expect(asked).toEqual([0]);
  });

  it("stay on the page while a later read fails, and after its last try, until one says otherwise", async () => {
    then = good("first");
    const change = open();
    await pass(50);
    expect(screen.getByText("first")).toBeVisible();
    then = unavailable;
    change(1);
    await pass(1_500);
    expect(screen.getByText("first")).toBeVisible();
    await pass(60_000);
    expect(asked).toHaveLength(6);
    expect(screen.getByText("first")).toBeVisible();
    then = good("second");
    change(2);
    await pass(50);
    expect(screen.getByText("second")).toBeVisible();
    expect(screen.queryByText("first")).not.toBeInTheDocument();
  });

  it("are never another task's", async () => {
    then = good("first");
    const change = open();
    await pass(50);
    then = unavailable;
    change(0, OTHER);
    await pass(60_000);
    expect(screen.queryByText("first")).not.toBeInTheDocument();
  });
});

// What the person does next waits for the gateway's word on this message, never for the list, which can be a long time
// coming. The list shown says it at once.
describe("WEB-U-641 a waiting message that is cancelled or dismissed", () => {
  it.each([
    ["is taken back", 204, "", "", true],
    ["is gone already", 404, "not_found", "", true],
    ["went out already", 409, "message_sent", "composer.alreadySent", true],
    ["can't be", 503, "store_unavailable", "composer.heldFailed", false],
  ] as const)(
    "%s: that is said at once, though the list can't be read",
    async (_, status, code, notice, gone) => {
      let done = false;
      function Cancelling() {
        const list = useHeldMessages(TASK, emptyTranscript(), true);
        return (
          <>
            <p>{list.held.map((message) => message.text).join(",")}</p>
            <output>{list.notice}</output>
            <button
              type="button"
              onClick={() =>
                void list
                  .remove(waiting("").items[0]!.id)
                  .then(() => (done = true))
              }
            >
              Cancel
            </button>
          </>
        );
      }
      next = [
        answers(() => json(200, waiting("first"))),
        answers(() =>
          status === 204
            ? new Response(null, { status })
            : refusal(status, code),
        ),
      ];
      then = unavailable;
      render(
        <QueryClientProvider client={new QueryClient()}>
          <Cancelling />
        </QueryClientProvider>,
      );
      await pass(50);
      expect(screen.getByText("first")).toBeVisible();
      screen.getByRole("button").click();
      await pass(100);
      expect(done).toBe(true);
      expect(screen.getByRole("status")).toHaveTextContent(notice);
      expect(screen.queryAllByText("first")).toHaveLength(gone ? 0 : 1);
      // The list is still asked for, as often as after any other fault, and brings nothing back.
      await pass(60_000);
      expect(asked).toHaveLength(7);
      expect(screen.queryAllByText("first")).toHaveLength(gone ? 0 : 1);
    },
  );

  it("are read at once when the stream says they changed, also between two tries of the first read", async () => {
    then = unavailable;
    const cache = new QueryClient();
    const at = (change: number) => (
      <QueryClientProvider client={cache}>
        <Waiting change={change} />
      </QueryClientProvider>
    );
    const { rerender } = render(at(0));
    await pass(3_500);
    expect(asked).toEqual([0, 1, 3]);
    then = answers(() => json(200, waiting("first")));
    rerender(at(1));
    await pass(50);
    expect(screen.getByText("first")).toBeVisible();
  });
});
