import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation } from "../protocol/generated/api";
import { leadId, team, teamId, teamMessage } from "../test/teams";

import { useTeamPage } from "./use-team-page";

// WEB-U-640: the lead's page of an ended team, opened for the first time. Nothing on its stream will ever say that the
// team changed, so what a passing fault kept it from reading is read again by the page itself. The requests are the
// page's own, down to the browser's fetch.
const task = {
  id: leadId,
  workspace_id: leadId,
  title: "Q3",
  team: { role: "lead", round: 1, id: teamId, state: "ended", helpers: 2 },
} as unknown as Conversation;

type Live = { version: number; lastSeq: number } | null;
function Page({ live, connection }: { live: Live; connection: string }) {
  const page = useTeamPage({
    conversation: task,
    teamsOn: true,
    live,
    connection,
    viewer: null,
  });
  return (
    <>
      {page.bar}
      {page.lines.map((line) => (
        <div key={line.key}>{line.node}</div>
      ))}
    </>
  );
}

const json = (status: number, body: unknown) =>
  new Response(JSON.stringify(body), {
    status,
    headers: { "content-type": "application/json" },
  });
const refusal = (status: number, code: string) =>
  json(status, { error: { code, message: code, retryable: status >= 500 } });
type Answer = (signal: AbortSignal) => Promise<Response>;
const ended = team({ state: "ended", stop_reason: "done" });
const log = {
  items: [teamMessage(1, "assign", { text: "Collect the Q3 figures." })],
  last_seq: 1,
  more: false,
};
const answers =
  (make: () => Response): Answer =>
  () =>
    Promise.resolve(make());
const good = {
  team: answers(() => json(200, ended)),
  log: answers(() => json(200, log)),
};
const cut: Answer = () => Promise.reject(new TypeError("Failed to fetch"));
const never: Answer = (signal) =>
  new Promise((_, reject) => {
    signal.addEventListener("abort", () =>
      reject(new DOMException("aborted", "AbortError")),
    );
  });
const unavailable = answers(() => refusal(503, "store_unavailable"));

/** What the next reads of each get, in turn; after those, the good answer, or `always`. */
let next: Record<"team" | "log", Answer[]>;
let always: Record<"team" | "log", Answer | null>;
/** When each was asked for, in ms after the page opened. */
let asked: Record<"team" | "log", number[]>;
let opened: number;

beforeEach(() => {
  vi.useFakeTimers();
  opened = Date.now();
  next = { team: [], log: [] };
  always = { team: null, log: null };
  asked = { team: [], log: [] };
  vi.stubGlobal("fetch", (url: string, init: RequestInit) => {
    const what = url.includes("/team/messages") ? "log" : "team";
    asked[what].push(Date.now() - opened);
    const answer = next[what].shift() ?? always[what] ?? good[what];
    // Nothing on a network answers within the same tick: the page shows what is between a question and its answer.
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

function open(live: Live = null) {
  const cache = new QueryClient();
  const at = (now: Live, connection = "live") => (
    <QueryClientProvider client={cache}>
      <Page live={now} connection={connection} />
    </QueryClientProvider>
  );
  const page = render(at(live));
  return {
    changed: (now: Live) => page.rerender(at(now)),
    /** The stream drops and comes back, which reads both again. */
    reconnected: () => {
      page.rerender(at(live, "reconnecting"));
      page.rerender(at(live));
    },
  };
}
const pass = (ms: number) => act(() => vi.advanceTimersByTimeAsync(ms));
const message = () =>
  screen.queryByText("To researcher: Collect the Q3 figures.");
const unread = () =>
  screen.queryByText("The team's messages couldn't be read.");
const strip = () => screen.queryByRole("region", { name: "Helpers" });

describe("WEB-U-640 a team read that fails in passing", () => {
  it("shows an ended team's messages at once when nothing fails", async () => {
    open();
    await pass(50);
    expect(message()).toBeVisible();
    expect(strip()).toBeVisible();
    await pass(120_000);
    expect(asked).toEqual({ team: [0], log: [0] });
  });

  it.each([
    ["the connection is cut", cut],
    ["the gateway is unavailable for a moment", unavailable],
    [
      "a server between answers for it",
      answers(() => new Response("<html>Bad Gateway</html>", { status: 502 })),
    ],
    ["no answer comes within 10 s", never],
  ])("reads both again by itself when %s", async (_, fault) => {
    next = { team: [fault], log: [fault] };
    open();
    await pass(12_000);
    expect(message()).toBeVisible();
    expect(strip()).toBeVisible();
    expect(unread()).not.toBeInTheDocument();
    expect([asked.team.length, asked.log.length]).toEqual([2, 2]);
  });

  it("tries four times more, waiting longer each time, and then leaves it to Try again", async () => {
    always.log = unavailable;
    open();
    await pass(300_000);
    expect(asked.log.map((ms) => Math.round(ms / 1000))).toEqual([
      0, 1, 3, 7, 15,
    ]);
    expect(unread()).toBeVisible();
    always.log = null;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await pass(50);
    expect(message()).toBeVisible();
    expect(unread()).not.toBeInTheDocument();
  });

  it("says nothing of one short fault, and says so from the second on while it goes on trying", async () => {
    next.log = [cut, cut];
    open();
    await pass(900);
    expect(unread()).not.toBeInTheDocument();
    await pass(200);
    expect(asked.log).toHaveLength(2);
    expect(unread()).toBeVisible();
    await pass(2_000);
    expect(message()).toBeVisible();
    expect(unread()).not.toBeInTheDocument();
  });

  it("reads each at once when its Try again is pressed while it waits", async () => {
    next = { team: [cut, cut], log: [cut, cut] };
    open();
    await pass(1_100);
    const buttons = screen.getAllByRole("button", { name: "Try again" });
    expect(buttons).toHaveLength(2);
    for (const button of buttons) fireEvent.click(button);
    await pass(50);
    expect(message()).toBeVisible();
    expect(strip()).toBeVisible();
    // The try it was waiting for doesn't come on top.
    await pass(60_000);
    expect([asked.team.length, asked.log.length]).toEqual([3, 3]);
  });

  it.each([
    ["404", answers(() => refusal(404, "no_team"))],
    ["403", answers(() => refusal(403, "forbidden"))],
    ["429", answers(() => refusal(429, "rate_limited"))],
    ["an answer it can't read", answers(() => json(200, { items: "none" }))],
  ])("never asks again by itself after %s", async (_, fault) => {
    always = { team: fault, log: fault };
    open();
    await pass(50);
    expect(unread()).toBeVisible();
    await pass(120_000);
    expect(asked).toEqual({ team: [0], log: [0] });
  });

  it.each([
    ["can't be read", answers(() => json(200, { items: "none" })), 2],
    ["is unavailable", unavailable, 10],
  ])(
    "asks once more for each change of the team, never without end, while the log %s",
    async (_, fault, most) => {
      always.log = fault;
      const page = open();
      await pass(60_000);
      page.changed({ version: ended.version, lastSeq: 1 });
      await pass(120_000);
      expect(asked.log.length).toBeLessThanOrEqual(most);
      expect(asked.log.length).toBeGreaterThan(most / 2);
      const before = asked.log.length;
      always.log = null;
      page.changed({ version: ended.version + 1, lastSeq: 1 });
      await pass(50);
      expect(asked.log).toHaveLength(before + 1);
      expect(message()).toBeVisible();
    },
  );

  it("keeps the messages and the strip it shows while later reads fail, with the alert after them", async () => {
    const page = open();
    await pass(50);
    always = { team: unavailable, log: unavailable };
    page.reconnected();
    const stays = () => {
      expect(strip()).toBeVisible();
      expect(message()).toBeVisible();
      const alert = screen.getByRole("alert");
      expect(alert).toHaveTextContent("The team's messages couldn't be read.");
      expect(
        (message() as HTMLElement).compareDocumentPosition(alert) &
          Node.DOCUMENT_POSITION_FOLLOWING,
      ).toBeTruthy();
    };
    await pass(1_500);
    expect(asked.log).toHaveLength(3);
    stays();
    await pass(60_000);
    expect(asked.log).toHaveLength(6);
    stays();
    always = { team: null, log: null };
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    await pass(50);
    expect(message()).toBeVisible();
    expect(unread()).not.toBeInTheDocument();
  });

  it("goes by what the stream says, not by the object it says it in", async () => {
    always.log = answers(() => json(200, { items: "none" }));
    const page = open({ version: ended.version, lastSeq: 1 });
    await pass(1_000);
    const before = asked.log.length;
    for (let render = 0; render < 10; render++) {
      page.changed({ version: ended.version, lastSeq: 1 });
      await pass(50);
    }
    expect(asked.log).toHaveLength(before);
  });
});
