import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation, User, Watcher } from "../protocol/generated/api";
import type { ParsedFrame } from "../protocol/validate";
import { conversationId, frame, ready, runId } from "../test/frames";
import { templates } from "../test/templates";
import { LIMITS } from "../test/user";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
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
  title: "Watch the chat",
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
const one = (id: string, command: string): Watcher => ({
  id,
  command,
  started_at: "2026-12-25T21:55:00Z",
});
/** What the runtime says at once, outside the journal (protocol revision 19). */
const now = (...watchers: Watcher[]) =>
  ({ type: "watchers.now", watchers }) as unknown as ParsedFrame;
/** A run that goes on: no event of the journal tells of a watcher before it ends. */
const going = [
  ready,
  frame(1, { type: "message.user", text: "Watch the chat.", attachments: [] }),
  frame(2, { type: "run.started", run_id: runId }),
  frame(3, { type: "step.started", step: 1, attempt: 1 }),
];

/** The list as the gateway answers it, and how often the page asked. */
let running: Watcher[] = [];
let asked = 0;
let client: QueryClient;
let state: Transcript;
let again: () => void;

async function open(frames: readonly ParsedFrame[]) {
  await preloadTurns();
  state = frames.reduce<Transcript>(apply, emptyTranscript());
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
  await screen.findByText("Watch the chat.");
}
/** The gateway's list changes, then its word of it comes. */
function comes(...watchers: Watcher[]) {
  running = watchers;
  state = apply(state, now(...watchers));
  act(() => again());
}

beforeEach(() => {
  running = [];
  asked = 0;
  vi.stubGlobal(
    "fetch",
    vi.fn<typeof globalThis.fetch>(async (input, init) => {
      // An answer never comes at once.
      await Promise.resolve();
      const request = new Request(
        new URL(input instanceof Request ? input.url : input, "http://x"),
        init,
      );
      const { pathname } = new URL(request.url);
      if (pathname.endsWith("/watchers/stop"))
        return new Response(null, { status: 202 });
      if (pathname.endsWith("/watchers")) {
        asked += 1;
        return Response.json({ watchers: running });
      }
      return Response.json({ items: [], next: null, next_after: null });
    }),
  );
});
afterEach(() => {
  client.clear();
  client.unmount();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

// WEB-U-809 (ADR-0042, protocol revision 19): a run's events follow one another without a gap, so a watcher's start and
// end are journaled only after it. Until then the page said "Stopping watchers…" for the rest of the run, and nothing at
// all of a watcher that began in it. The runtime now says at once which run.
describe("WEB-U-809 the watchers that run now", () => {
  it("shows one that began in the run, and no more once it is stopped, while the agent works", async () => {
    await open(going);
    expect(screen.queryByText(/^Watching: /)).toBeNull();
    comes(one("w1", "python3 watch_chat.py"));
    expect(await screen.findByText(/^Watching: 1/)).toHaveTextContent(
      "Watching: 1 · python3 watch_chat.py",
    );
    fireEvent.click(screen.getByRole("button", { name: "Stop watchers" }));
    expect(await screen.findByText("Stopping watchers…")).toBeVisible();
    comes();
    await waitFor(() => expect(screen.queryByText(/^Watching: /)).toBeNull());
    expect(screen.queryByText("Stopping watchers…")).toBeNull();
  });

  it("shows it on a page that opens in the middle of the run", async () => {
    running = [one("w1", "python3 watch_chat.py")];
    await open([going[0]!, now(...running), ...going.slice(1)]);
    expect(await screen.findByText(/^Watching: 1/)).toBeVisible();
  });

  it("shows a command as the words it is, never as anything else", async () => {
    await open(going);
    comes(one("w1", 'echo "<b>bold</b> **x** [a](http://localhost/)"'));
    const line = await screen.findByText(/^Watching: 1/);
    expect(line).toHaveTextContent(
      'echo "<b>bold</b> **x** [a](http://localhost/)"',
    );
    expect(line.querySelector("b, strong, a")).toBeNull();
  });

  // Each runtime says how it stands when it connects, so every task's page would ask for a list of nothing.
  it("asks nothing for a task whose runtime says that none runs", async () => {
    await open([going[0]!, now(), ...going.slice(1)]);
    comes();
    await act(async () => {});
    expect(asked).toBe(0);
  });
});
