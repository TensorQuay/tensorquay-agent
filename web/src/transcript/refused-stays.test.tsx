import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import type { Event, ServerFrame } from "../protocol/generated/protocol";
import { conversationId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { applyAt, emptyTranscript } from "./reducer";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));

const conversation: Conversation = {
  id: conversationId,
  owner_id: conversationId,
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

/** A row as the gateway answers it (GET /api/v1/conversations/{id}/egress-refusals). */
const row = (
  run_id: string | null,
  host: string,
  reason = "not_listed",
  n = 1,
) => ({
  id: `0195d8c0-0000-7000-8000-0000000001${String(n).padStart(2, "0")}`,
  run_id,
  host,
  port: 443,
  reason,
  first_at: "2026-01-01T00:00:01Z",
  last_at: "2026-01-01T00:00:01Z",
});

/** What the read of the refused sites answers, call by call; the last answer stands. Null: a server without it. */
let answers: (ReturnType<typeof row>[] | null)[];
let reads: string[];
/** The `next` of each answer, call by call; null where nothing is said. */
let nexts: string[];
const PATH = `/api/v1/conversations/${conversationId}/egress-refusals`;

const event = (seq: number, run: string, body: Event): ServerFrame => ({
  type: "event",
  seq,
  run_id: run,
  step: 1,
  ts: new Date(Date.UTC(2026, 0, 1) + seq * 100).toISOString(),
  event: body,
});

/** One finished run that ran a command; its question is `text`. */
const turn = (from: number, run: string, text: string): ServerFrame[] => [
  event(from, run, { type: "message.user", text, attachments: [] }),
  event(from + 1, run, { type: "run.started", run_id: run }),
  event(from + 2, run, { type: "step.started", step: 1, attempt: 1 }),
  event(from + 3, run, { type: "run.completed", run_id: run }),
];

const refusal = (host: string): ServerFrame => ({
  type: "error",
  code: "egress_denied",
  message: "Internal detail",
  retryable: false,
  target: { host, port: 443 },
});

/** The page's transcript from these frames; one that starts later has its earlier turns not loaded. */
const show = (
  frames: ServerFrame[],
  connection: "live" | "reconnecting" = "live",
) =>
  vi.mocked(useTranscript).mockReturnValue({
    transcript: {
      ...frames.reduce((state, frame) => applyAt(state, frame, 0), {
        ...emptyTranscript(),
        lastSeq: Number((frames[0] as { seq: number }).seq) - 1,
      }),
      sandbox: "ready",
    },
    connection,
  });

let cache: QueryClient;
const view = () =>
  render(<LiveConversation conversation={conversation} />, {
    wrapper: ({ children }) => (
      <QueryClientProvider client={cache}>{children}</QueryClientProvider>
    ),
  });

/** The page is there with its question, so a missing sentence is missing and not merely late or unmounted. */
const asked = (text: string) =>
  expect(screen.getByText(text)).toBeInTheDocument();

/** Every sentence of the page that names `host`. */
const naming = (host: string) =>
  screen.queryAllByText((_, element) =>
    Boolean(
      element?.textContent.includes(`${host}:443`) &&
      ![...element.children].some((child) =>
        child.textContent.includes(`${host}:443`),
      ),
    ),
  );
const said = async (host: string) => {
  await waitFor(() => expect(naming(host)).toHaveLength(1));
  return naming(host)[0]!;
};
const before = (a: Element, b: Element) =>
  Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);

beforeEach(() => {
  answers = [[]];
  reads = [];
  nexts = [];
  cache = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
  vi.spyOn(api, "keyUses").mockResolvedValue({ items: [], next: null });
  vi.stubGlobal(
    "fetch",
    vi.fn((input: RequestInfo | URL) => {
      const url = input instanceof Request ? input.url : String(input);
      const missing = Response.json(
        { code: "not_found", message: "not found" },
        { status: 404 },
      );
      if (!url.includes(PATH)) return Promise.resolve(missing);
      const items = answers[Math.min(reads.length, answers.length - 1)];
      const next = nexts[reads.length] ?? null;
      reads.push(url);
      return Promise.resolve(
        items ? Response.json({ items, next, more: false }) : missing,
      );
    }),
  );
});
afterEach(() => {
  cache.clear();
  cache.unmount();
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

describe("WEB-U-880 a site refused to a task stays told", () => {
  it("says a stored refusal once, in the turn of its run", async () => {
    answers = [
      [row("run-2", "b.invalid", "not_listed", 2), row("run-1", "a.invalid")],
    ];
    show([
      ...turn(1, "run-1", "First question"),
      ...turn(5, "run-2", "Second question"),
    ]);
    view();
    asked("Second question");
    const first = await said("a.invalid");
    const second = await said("b.invalid");
    const question = screen.getByText("Second question");
    expect(before(screen.getByText("First question"), first)).toBe(true);
    expect(before(first, question)).toBe(true);
    expect(before(question, second)).toBe(true);
  });

  it("says a refusal that came live and is stored once, with the stored reason", async () => {
    answers = [[], [row("run-1", "a.invalid", "disabled")]];
    const frames = turn(1, "run-1", "First question");
    show(frames);
    const page = view();
    await waitFor(() => expect(reads).toHaveLength(1));
    show([...frames, refusal("a.invalid")]);
    page.rerender(<LiveConversation conversation={conversation} />);
    // The live frame says no reason, so the rows are read again.
    await waitFor(() => expect(reads).toHaveLength(2));
    await waitFor(() =>
      expect(naming("a.invalid")[0]).toHaveTextContent(
        "internet access is turned off",
      ),
    );
    expect(naming("a.invalid")).toHaveLength(1);
  });

  it("adds no line where the fetch tool's own already names the site", async () => {
    answers = [[row("run-1", "a.invalid", "disabled")]];
    const [asked, started, step, ended] = turn(1, "run-1", "First question");
    show([
      asked!,
      started!,
      step!,
      event(4, "run-1", {
        type: "tool.call",
        call_id: "fetch",
        name: "fetch_url",
        arguments: { url: "https://a.invalid/data" },
      }),
      event(5, "run-1", { type: "tool.start", call_id: "fetch" }),
      event(6, "run-1", {
        type: "tool.end",
        call_id: "fetch",
        status: "error",
        exit_code: null,
        failure: {
          code: "egress_denied",
          target: { host: "a.invalid", port: 443 },
        },
      }),
      { ...ended!, seq: 7 } as ServerFrame,
    ]);
    view();
    await waitFor(() => expect(reads).toHaveLength(1));
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(naming("a.invalid")).toHaveLength(1);
  });

  it("gives the fetch tool's line the stored reason, also when it came live", async () => {
    answers = [[row("run-1", "a.invalid", "disabled")]];
    const [asked, started, step, ended] = turn(1, "run-1", "First question");
    show([
      asked!,
      started!,
      step!,
      event(4, "run-1", {
        type: "tool.call",
        call_id: "fetch",
        name: "fetch_url",
        arguments: { url: "https://A.invalid./data" },
      }),
      event(5, "run-1", { type: "tool.start", call_id: "fetch" }),
      refusal("a.invalid"),
      event(6, "run-1", {
        type: "tool.end",
        call_id: "fetch",
        status: "error",
        exit_code: null,
        failure: {
          code: "egress_denied",
          // As the program wrote it.
          target: { host: "A.invalid.", port: 443 },
        },
      }),
      { ...ended!, seq: 7 } as ServerFrame,
    ]);
    view();
    expect(
      await screen.findByText(
        /couldn't reach a\.invalid\.?:443: internet access is turned off/i,
      ),
    ).toBeInTheDocument();
    expect(screen.queryAllByText(/couldn't reach a\.invalid/i)).toHaveLength(1);
  });

  it("says both reasons of one site, the live line's first", async () => {
    answers = [
      [
        {
          ...row("run-1", "a.invalid", "private", 2),
          first_at: "2026-01-01T00:00:09Z",
        },
        row("run-1", "a.invalid", "not_listed", 1),
      ],
    ];
    show([...turn(1, "run-1", "First question"), refusal("a.invalid")]);
    view();
    await waitFor(() => expect(naming("a.invalid")).toHaveLength(2));
    expect(naming("a.invalid").map((line) => line.textContent)).toEqual([
      expect.stringContaining("wasn't on the list"),
      expect.stringContaining("private network"),
    ]);
  });

  it("says a site refused again in the next run in that run's turn too", async () => {
    answers = [
      [
        row("run-2", "a.invalid", "not_listed", 2),
        row("run-1", "a.invalid", "not_listed", 1),
      ],
    ];
    // Both came live, within one minute.
    show([
      ...turn(1, "run-1", "First question"),
      refusal("a.invalid"),
      ...turn(5, "run-2", "Second question"),
      refusal("a.invalid"),
    ]);
    view();
    await waitFor(() => expect(naming("a.invalid")).toHaveLength(2));
    const question = screen.getByText("Second question");
    const [first, second] = naming("a.invalid");
    expect(before(first!, question)).toBe(true);
    expect(before(question, second!)).toBe(true);
  });

  it("says one of no run at the task's level", async () => {
    answers = [[row(null, "left.invalid")]];
    show(turn(1, "run-1", "First question"));
    view();
    asked("First question");
    await said("left.invalid");
  });

  it("keeps one of a run that isn't loaded back until the run is", async () => {
    answers = [[row("run-1", "a.invalid")]];
    const second = turn(5, "run-2", "Second question");
    show(second);
    const page = view();
    asked("Second question");
    await waitFor(() => expect(reads).toHaveLength(1));
    await act(() => new Promise((resolve) => setTimeout(resolve, 50)));
    expect(naming("a.invalid")).toHaveLength(0);
    show([...turn(1, "run-1", "First question"), ...second]);
    page.rerender(<LiveConversation conversation={conversation} />);
    const line = await said("a.invalid");
    expect(before(line, screen.getByText("Second question"))).toBe(true);
  });

  it("reads them again after a lost connection", async () => {
    vi.spyOn(api, "conversation").mockResolvedValue(conversation);
    answers = [[], [row("run-1", "a.invalid")]];
    const frames = turn(1, "run-1", "First question");
    show(frames);
    const page = view();
    await waitFor(() => expect(reads).toHaveLength(1));
    expect(naming("a.invalid")).toHaveLength(0);
    // The same transcript throughout: nothing came live, so only the connection can make the page read again.
    const { transcript } = vi.mocked(useTranscript)("");
    for (const connection of ["reconnecting", "live"] as const) {
      vi.mocked(useTranscript).mockReturnValue({ transcript, connection });
      page.rerender(<LiveConversation conversation={conversation} />);
    }
    await said("a.invalid");
    expect(reads).toHaveLength(2);
  });

  it("reads on where one answer doesn't hold them all", async () => {
    answers = [
      [row("run-1", "b.invalid", "not_listed", 2)],
      [row("run-1", "a.invalid", "not_listed", 1)],
    ];
    nexts = [answers[0]![0]!.id];
    show(turn(1, "run-1", "First question"));
    view();
    await said("a.invalid");
    await said("b.invalid");
    expect(reads.map((url) => new URL(url, "http://x").search)).toEqual([
      "?limit=100",
      `?limit=100&before=${nexts[0]}`,
    ]);
  });

  it("still says the live one where an older server keeps none", async () => {
    answers = [null];
    show([...turn(1, "run-1", "First question"), refusal("a.invalid")]);
    view();
    await waitFor(() => expect(reads.length).toBeGreaterThan(0));
    await said("a.invalid");
  });
});

describe("WEB-U-881 a refused site is told with its own reason", () => {
  const start = "The agent couldn't reach a.invalid:443";
  it.each([
    [
      "not_listed",
      `${start}: it wasn't on the list of allowed sites. An administrator can allow it under Settings › Administration › Internet access.`,
    ],
    [
      "private",
      `${start}: it is an address of a private network. An administrator can allow it as an internal server.`,
    ],
    [
      "disabled",
      `${start}: internet access is turned off for this installation.`,
    ],
    [
      "internal_forbidden",
      `${start}: it is an internal server, and this installation doesn't allow it.`,
    ],
    [
      "internal_unconfigured",
      `${start}: it is an internal server, and this installation isn't set up for internal servers.`,
    ],
    [
      "internal_unverified",
      `${start}: it is an internal server, and this installation couldn't check it just then. Try again in a minute.`,
    ],
    [
      "key_over_plain_http",
      `${start}: a key is never sent over plain http. Use https.`,
    ],
  ])("says why for %s", async (reason, words) => {
    answers = [[row("run-1", "a.invalid", reason)]];
    show(turn(1, "run-1", "First question"));
    view();
    expect(await screen.findByText(words)).toBeInTheDocument();
  });

  it("names the site and no reason for one that it doesn't know", async () => {
    answers = [[row("run-1", "a.invalid", "from_a_newer_server")]];
    show(turn(1, "run-1", "First question"));
    view();
    expect(await screen.findByText(`${start}.`)).toBeInTheDocument();
  });

  it("names the site and no reason for the live frame alone", async () => {
    show([...turn(1, "run-1", "First question"), refusal("a.invalid")]);
    view();
    expect(await screen.findByText(`${start}.`)).toBeInTheDocument();
  });
});
