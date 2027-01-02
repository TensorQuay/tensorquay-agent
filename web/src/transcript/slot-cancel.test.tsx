import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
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
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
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
const TEXT = "Review the workspace";
const waiting: QueuedMessage = {
  id: "7",
  text: TEXT,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-01-01T00:00:00Z",
  state: "waiting_for_slot",
};
const queued: Transcript = {
  ...emptyTranscript(),
  sandbox: "queued",
  queue: { ahead: 1 },
};

/** The stream's view of the task, which the test moves on as the gateway would; `opening` while its history loads. */
function stream(transcript: Transcript, opening?: Transcript) {
  vi.mocked(useTranscript).mockReturnValue({
    transcript,
    connection: "live",
    ...(opening && { opening }),
  });
}
/** The gateway's number for a new task's first message. */
const FIRST_ID = "7";
function page(initialMessage: string | null = null) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  const view = () => (
    <QueryClientProvider client={cache}>
      <LiveConversation
        conversation={conversation}
        initialMessage={
          initialMessage === null
            ? null
            : { id: FIRST_ID, text: initialMessage }
        }
      />
    </QueryClientProvider>
  );
  const result = render(view());
  return { rerender: () => result.rerender(view()) };
}
const bubbles = () =>
  screen.queryAllByRole("article", { name: "Your message" });
const cancel = () =>
  screen.getByRole("button", { name: "Cancel this message" });

beforeEach(() => {
  stream(queued);
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
});
afterEach(() => vi.restoreAllMocks());

// A screen review before 17.0 (GW-I-173): a message waiting for a free slot couldn't be taken back. It shows with
// Cancel, from the gateway's list, so a reload or another tab can cancel it too; the task then stops waiting.
describe("WEB-U-167 a message waiting for a slot can be cancelled", () => {
  it("shows the waiting message with Cancel after a reload, when the tab never sent it", async () => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [waiting] });
    page();
    await waitFor(() => expect(bubbles()).toHaveLength(1));
    expect(bubbles()[0]).toHaveTextContent(TEXT);
    expect(within(bubbles()[0]!).getByRole("button")).toBe(cancel());
    // TEST: WEB-U-161
    // Said once, in the header (WEB-U-161): the message adds no line of its own.
    expect(screen.queryByText("Sending…")).toBeNull();
  });

  it("shows the tab's own message once, and cancels it: it goes, and the task stops waiting", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    const remove = vi
      .spyOn(api, "cancelQueuedMessage")
      .mockResolvedValue(undefined);
    const { rerender } = page(TEXT);
    await waitFor(() =>
      expect(
        screen.queryAllByRole("button", { name: "Cancel this message" }),
      ).toHaveLength(1),
    );
    expect(bubbles()).toHaveLength(1);
    list.mockResolvedValue({ items: [] });
    fireEvent.click(cancel());
    await waitFor(() =>
      expect(remove).toHaveBeenCalledWith(conversationId, "7"),
    );
    // The gateway's message.queue, then session.ready destroyed with no queue.
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    stream({ ...queued, sandbox: "destroyed", queue: null, heldVersion: 1 });
    rerender();
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(0);
    expect(screen.queryByText("Sending…")).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message" })).toBeEnabled();
  });

  it("lets the tab's own message go when another tab cancels it", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockResolvedValue({ items: [] });
    stream({ ...queued, heldVersion: 1 });
    rerender();
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    stream({ ...queued, sandbox: "destroyed", queue: null, heldVersion: 1 });
    rerender();
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(0);
    expect(screen.queryByText("Sending…")).toBeNull();
  });

  // Gone from the list is cancelled; listed as sent went out, and stays on screen until the transcript has it.
  it("keeps the tab's own message once it went out", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    // Read again (a reconnect) after it went out, before the stream says the sandbox is up.
    list.mockResolvedValue({ items: [{ ...waiting, state: "sent" }] });
    stream({ ...queued, sandbox: "creating", queue: null, heldVersion: 1 });
    rerender();
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(1);
    expect(bubbles()[0]).toHaveTextContent(`${TEXT}Starting…`);
    stream({ ...queued, sandbox: "ready", queue: null, heldVersion: 1 });
    rerender();
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(1);
    expect(bubbles()[0]).toHaveTextContent(`${TEXT}Sending…`);
    expect(
      screen.queryByRole("button", { name: "Cancel this message" }),
    ).toBeNull();
  });

  // TEST: WEB-U-895
  // Nobody has it before the environment stands, so the gateway takes it back until then (GW-I-595; decided on 29 Dec 2026).
  it("offers Cancel while its environment starts: the task is empty then, and the words are in the box", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    const remove = vi
      .spyOn(api, "cancelQueuedMessage")
      .mockResolvedValue(undefined);
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    stream({ ...queued, sandbox: "creating", queue: null });
    rerender();
    await waitFor(() =>
      expect(bubbles()[0]).toHaveTextContent(`${TEXT}Starting…`),
    );
    list.mockResolvedValue({ items: [] });
    fireEvent.click(cancel());
    await waitFor(() =>
      expect(remove).toHaveBeenCalledWith(conversationId, "7"),
    );
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    const box = screen.getByRole("textbox", { name: "Message" });
    expect(box).toHaveValue(TEXT);
    // Its environment comes up all the same, and then nothing waits.
    stream({ ...queued, sandbox: "ready", queue: null, heldVersion: 1 });
    rerender();
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(0);
    expect(screen.queryByText(/Starting…|Sending…/)).toBeNull();
    expect(box).toBeEnabled();
    expect(box).toHaveValue(TEXT);
  });

  it("leaves what was written in the box meanwhile", async () => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [waiting] });
    vi.spyOn(api, "cancelQueuedMessage").mockResolvedValue(undefined);
    page();
    await waitFor(() => expect(cancel()).toBeVisible());
    const box = screen.getByRole("textbox", { name: "Message" });
    // Pressed first, and written while the gateway hasn't answered yet.
    fireEvent.click(cancel());
    fireEvent.change(box, { target: { value: "Something else" } });
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    expect(box).toHaveValue("Something else");
  });

  // Put back after its environment was lost, it is held, and the gateway takes a held one back at any time.
  it("offers Cancel on one put back while the next environment starts", async () => {
    stream({
      ...queued,
      sandbox: "creating",
      queue: null,
      recovery: { losses: 1, seconds: null, from: null, at: null },
    });
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [{ ...waiting, state: "held" }],
      seq: 0,
    });
    const remove = vi
      .spyOn(api, "cancelQueuedMessage")
      .mockResolvedValue(undefined);
    page();
    await waitFor(() => expect(cancel()).toBeVisible());
    fireEvent.click(cancel());
    await waitFor(() =>
      expect(remove).toHaveBeenCalledWith(conversationId, "7"),
    );
  });

  it("says a message that had already started did, and leaves it be", async () => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [waiting] });
    vi.spyOn(api, "cancelQueuedMessage").mockRejectedValue(
      new ApiError(409, "message_sent", "Sent"),
    );
    page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    fireEvent.click(cancel());
    expect(await screen.findByText("It had already started.")).toBeVisible();
    expect(bubbles()).toHaveLength(1);
  });

  // TEST: WEB-U-641
  // It is on its way, not cancelled: it stays on the screen, without Cancel, also while the list can't be read.
  it("takes only its Cancel away when it had already started and the list can't be read", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    vi.spyOn(api, "cancelQueuedMessage").mockRejectedValue(
      new ApiError(409, "message_sent", "Sent"),
    );
    page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockRejectedValue(new ApiError(503, "store_unavailable", "refused"));
    fireEvent.click(cancel());
    expect(await screen.findByText("It had already started.")).toBeVisible();
    expect(
      screen.queryByRole("button", { name: "Cancel this message" }),
    ).toBeNull();
    expect(bubbles()).toHaveLength(1);
    expect(bubbles()[0]).toHaveTextContent(TEXT);
  });

  // The list is read when the task starts waiting; once its message went out, the transcript has it, not the list.
  it("shows no waiting message once the task no longer waits", async () => {
    stream({ ...queued, sandbox: "ready", queue: null });
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    page();
    await waitFor(() => expect(list).toHaveBeenCalled());
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(0);
    expect(
      screen.queryByRole("button", { name: "Cancel this message" }),
    ).toBeNull();
  });
});

// TEST: WEB-U-866
// WEB-U-866 (found by a reading on 28 Dec 2026): cancelled after its environment was lost, the tab's own message came
// back as "Sending…" once the next one was up, and the box took nothing more until the page was loaded again.
describe("WEB-U-866 a cancelled message of this tab's own is over, however it waited", () => {
  const lost = {
    ...queued,
    sandbox: "creating" as const,
    queue: null,
    recovery: { losses: 1, seconds: null, from: null, at: null },
  };
  const up = {
    ...queued,
    sandbox: "ready" as const,
    queue: null,
    heldVersion: 1,
  };
  const free = async () => {
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    await act(() => Promise.resolve());
    expect(screen.queryByText(/Sending…|Starting…/)).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message" })).toBeEnabled();
  };

  it.each(["here", "in another tab"])(
    "one put back while the next environment starts, cancelled %s",
    async (where) => {
      stream(lost);
      const list = vi
        .spyOn(api, "queuedMessages")
        .mockResolvedValue({ items: [{ ...waiting, state: "held" }], seq: 0 });
      vi.spyOn(api, "cancelQueuedMessage").mockResolvedValue(undefined);
      const { rerender } = page(TEXT);
      await waitFor(() => expect(cancel()).toBeVisible());
      list.mockResolvedValue({ items: [], seq: 0 });
      if (where === "here") fireEvent.click(cancel());
      stream({ ...lost, heldVersion: 1 });
      rerender();
      await waitFor(() => expect(bubbles()).toHaveLength(0));
      stream(up);
      rerender();
      await free();
    },
  );

  it("one put back, cancelled elsewhere, and the page hears of it once the next environment is up", async () => {
    stream(lost);
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [{ ...waiting, state: "held" }], seq: 0 });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockResolvedValue({ items: [], seq: 0 });
    stream(up);
    rerender();
    await free();
  });

  // It was handed to an environment, put back and cancelled between two readings of the list.
  it("one the page only saw handed over", async () => {
    stream({ ...up, heldVersion: 0, lastSeq: 4 });
    const list = vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [{ ...waiting, state: "sent", taken: false }],
      seq: 4,
    });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(bubbles()).toHaveLength(1));
    await waitFor(() => expect(list).toHaveBeenCalled());
    // The list is ahead of the page: a turn that took it may still be on its way.
    list.mockResolvedValue({ items: [], seq: 6 });
    stream({ ...up, lastSeq: 4 });
    rerender();
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(1);
    expect(screen.getByRole("textbox", { name: "Message" })).toBeDisabled();
    // The page has come as far, and no turn took it.
    stream({ ...up, lastSeq: 6 });
    rerender();
    await free();
  });

  it("one put back, while the page is still behind the list", async () => {
    stream({ ...lost, lastSeq: 3 });
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [{ ...waiting, state: "held" }], seq: 9 });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockResolvedValue({ items: [], seq: 9 });
    stream({ ...up, lastSeq: 3 });
    rerender();
    await free();
  });

  it("but one that got its place and was taken stays until its turn has come", async () => {
    stream({ ...queued, lastSeq: 4 });
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting], seq: 4 });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockResolvedValue({ items: [], seq: 6 });
    stream({ ...up, lastSeq: 4 });
    rerender();
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(1);
    expect(screen.getByRole("textbox", { name: "Message" })).toBeDisabled();
  });

  it("one that waits for a place while the task's history still loads", async () => {
    const replayed = {
      ...emptyTranscript(),
      sandbox: "ready" as const,
      lastSeq: 3,
    };
    stream(replayed, queued);
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting], seq: 9 });
    vi.spyOn(api, "cancelQueuedMessage").mockResolvedValue(undefined);
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockResolvedValue({ items: [], seq: 9 });
    fireEvent.click(cancel());
    // At once, and not only when the history is in.
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    stream({ ...replayed, lastSeq: 9, heldVersion: 1 });
    rerender();
    await free();
  });
});

// WEB-U-387 (a team demo before 17.0; GW-I-298): the lead's wake, waiting for a slot or for its turn on the files,
// showed as the person's own message: the model's sentence, raw, with Cancel, which would have withdrawn the wake. The
// list marks it (`team_wake`): it reads as the gateway's quiet notice, as the transcript's wake does (WEB-U-237), with
// no Cancel, and never takes the place of the person's own message.
describe("WEB-U-387 a waiting team wake is the gateway's notice", () => {
  const SENTENCE =
    "New messages from your helpers since message 0. Read them with read_reports; end your turn when you are waiting for more.";
  const wake: QueuedMessage = {
    ...waiting,
    id: "9",
    text: SENTENCE,
    team_wake: { after: 0 },
  };
  const notices = () => screen.queryAllByText("New team messages");

  it("shows the quiet notice, not the sentence, and no Cancel", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [wake] });
    page();
    await waitFor(() => expect(list).toHaveBeenCalled());
    await waitFor(() => expect(notices()).toHaveLength(1));
    expect(notices()[0]).toHaveClass("transcript-notice");
    expect(bubbles()).toHaveLength(0);
    expect(document.body).not.toHaveTextContent("read_reports");
    expect(document.body).not.toHaveTextContent("since message");
    expect(
      screen.queryByRole("button", { name: "Cancel this message" }),
    ).toBeNull();
  });

  it("stays the notice, with no Cancel, while the sandbox starts", async () => {
    stream({ ...queued, sandbox: "creating", queue: null });
    vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [wake] });
    page();
    await waitFor(() => expect(notices()).toHaveLength(1));
    expect(screen.queryByRole("button", { name: /^Cancel/ })).toBeNull();
  });

  it("leaves the person's own waiting message theirs, with its Cancel", async () => {
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [wake, waiting],
    });
    page();
    await waitFor(() => expect(bubbles()).toHaveLength(1));
    expect(bubbles()[0]).toHaveTextContent(TEXT);
    expect(within(bubbles()[0]!).getByRole("button")).toBe(cancel());
    expect(notices()).toHaveLength(1);
  });

  // WEB-U-420: the notice and the person's message keep the gateway's order, the earlier first.
  it("shows the notice after the person's message queued before it, and before one queued after", async () => {
    const before = (a: Element, b: Element) =>
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    const list = vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [{ ...wake, created_at: "2026-01-01T00:00:05Z" }, waiting],
    });
    const { rerender } = page();
    await waitFor(() => expect(bubbles()).toHaveLength(1));
    expect(notices()).toHaveLength(1);
    expect(before(bubbles()[0]!, notices()[0]!)).toBe(true);
    list.mockResolvedValue({
      items: [
        { ...waiting, created_at: "2026-01-01T00:00:09Z" },
        { ...wake, created_at: "2026-01-01T00:00:05Z" },
      ],
    });
    stream({ ...queued, heldVersion: 1 });
    rerender();
    // The re-read list renders a moment after its read: wait for the order, not the call.
    await waitFor(() =>
      expect(before(notices()[0]!, bubbles()[0]!)).toBe(true),
    );
    expect(list).toHaveBeenCalledTimes(2);
  });

  // WEB-U-420: the gateway writes RFC 3339 without a fraction on a whole second and without trailing zeros, so the
  // order is by time, not by text ("…:05Z" is before "…:05.5Z").
  it("orders by time when one stamp has a fraction and the other none", async () => {
    const before = (a: Element, b: Element) =>
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [
        { ...wake, created_at: "2026-01-01T00:00:05.5Z" },
        { ...waiting, created_at: "2026-01-01T00:00:05Z" },
      ],
    });
    page();
    await waitFor(() => expect(bubbles()).toHaveLength(1));
    expect(before(bubbles()[0]!, notices()[0]!)).toBe(true);
  });

  // WEB-U-420: among several waiting messages, the notice takes its place by time.
  it("puts the notice between the messages queued before and after it", async () => {
    const before = (a: Element, b: Element) =>
      Boolean(a.compareDocumentPosition(b) & Node.DOCUMENT_POSITION_FOLLOWING);
    vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [
        {
          ...waiting,
          id: "7",
          text: "First",
          created_at: "2026-01-01T00:00:01Z",
        },
        { ...wake, created_at: "2026-01-01T00:00:03Z" },
        {
          ...waiting,
          id: "8",
          text: "Second",
          created_at: "2026-01-01T00:00:06Z",
        },
      ],
    });
    page();
    await waitFor(() => expect(bubbles()).toHaveLength(2));
    const [first, second] = bubbles();
    expect(before(first!, notices()[0]!)).toBe(true);
    expect(before(notices()[0]!, second!)).toBe(true);
  });

  it("keeps the tab's own message when the wake leaves the list", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [wake, waiting] });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    // The wake went out (sent, not held: unlisted); the person's message still waits.
    list.mockResolvedValue({ items: [waiting] });
    stream({ ...queued, heldVersion: 1 });
    rerender();
    await waitFor(() => expect(notices()).toHaveLength(0));
    expect(bubbles()).toHaveLength(1);
    expect(cancel()).toBeVisible();
    // Then the person's own goes out: still this tab's, shown until the transcript has it (as WEB-U-167's).
    list.mockResolvedValue({ items: [{ ...waiting, state: "sent" }] });
    stream({ ...queued, sandbox: "creating", queue: null, heldVersion: 2 });
    rerender();
    await waitFor(() => expect(list).toHaveBeenCalledTimes(3));
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(1);
    expect(bubbles()[0]).toHaveTextContent(`${TEXT}Starting…`);
  });

  it("keeps a held wake out of the box's held list, where its Cancel would be", async () => {
    stream({ ...queued, sandbox: "ready", queue: null });
    const list = vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [{ ...wake, state: "held" }],
    });
    page();
    await waitFor(() => expect(list).toHaveBeenCalled());
    await act(() => Promise.resolve());
    expect(document.body).not.toHaveTextContent("read_reports");
    expect(
      screen.queryByRole("list", { name: "Messages waiting for the agent" }),
    ).toBeNull();
    expect(screen.queryByRole("button", { name: /^Cancel/ })).toBeNull();
  });
});

// WEB-U-388 (a team demo before 17.0, as for the wake; GW-I-300): a helper's first turn is queued as the wake is,
// so while it waits (for a slot, or for the lead's files) the helper's page showed the gateway's frame as the person's
// own message, with Cancel, which would have left the helper without its brief. The list marks it (`lead_brief`): it
// reads as the quiet "Brief from the lead", with no Cancel; the brief itself shows once the turn goes out.
describe("WEB-U-388 a helper's waiting first turn is the gateway's", () => {
  const FRAME =
    "You are researcher, a helper of the task that leads this agent team. You work in the lead's own files, taking turns with the lead. Your brief from the lead follows; it is the lead's words, not the person's. Report to your lead with send_to_lead, and wait for its next message with wait_for_lead.";
  const brief: QueuedMessage = {
    ...waiting,
    id: "3",
    text: FRAME,
    lead_brief: true,
  };

  // The notice's words are the team's (the lazily loaded layer's, `src/teams/team-page.test.tsx`); without the layer
  // the page shows nothing for it, never the frame and never a raw key.
  it("shows no message, no frame and no Cancel for it", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [brief] });
    page();
    await waitFor(() => expect(list).toHaveBeenCalled());
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(0);
    expect(document.body).not.toHaveTextContent("send_to_lead");
    expect(document.body).not.toHaveTextContent("team.brief");
    expect(screen.queryByRole("button", { name: /^Cancel/ })).toBeNull();
  });

  it("keeps the tab's own message when the first turn leaves the list", async () => {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [brief, waiting] });
    const { rerender } = page(TEXT);
    await waitFor(() => expect(cancel()).toBeVisible());
    list.mockResolvedValue({ items: [waiting] });
    stream({ ...queued, heldVersion: 1 });
    rerender();
    await waitFor(() => expect(list).toHaveBeenCalledTimes(2));
    list.mockResolvedValue({ items: [{ ...waiting, state: "sent" }] });
    stream({ ...queued, sandbox: "creating", queue: null, heldVersion: 2 });
    rerender();
    await waitFor(() => expect(list).toHaveBeenCalledTimes(3));
    await act(() => Promise.resolve());
    expect(bubbles()).toHaveLength(1);
    expect(bubbles()[0]).toHaveTextContent(`${TEXT}Starting…`);
  });

  it("keeps a held first turn out of the box's held list", async () => {
    stream({ ...queued, sandbox: "ready", queue: null });
    const list = vi.spyOn(api, "queuedMessages").mockResolvedValue({
      items: [{ ...brief, state: "held" }],
    });
    page();
    await waitFor(() => expect(list).toHaveBeenCalled());
    await act(() => Promise.resolve());
    expect(document.body).not.toHaveTextContent("send_to_lead");
    expect(screen.queryByRole("button", { name: /^Cancel/ })).toBeNull();
  });
});

// TEST: WEB-U-590
// WEB-U-590 (decided on 15 Dec 2026, WEB-U-273's rule): a waiting message's Cancel pressed from the keyboard takes the
// message away; the composer's box takes the focus, in its kept form while the task still waits, not the page. A focus
// the person moved elsewhere stays there.
describe("WEB-U-590 a waiting message's Cancel that goes hands the focus to the box", () => {
  async function cancelled(focus: () => HTMLElement) {
    const list = vi
      .spyOn(api, "queuedMessages")
      .mockResolvedValue({ items: [waiting] });
    vi.spyOn(api, "cancelQueuedMessage").mockResolvedValue(undefined);
    page();
    await waitFor(() => expect(bubbles()).toHaveLength(1));
    list.mockResolvedValue({ items: [] });
    const focused = focus();
    focused.focus();
    fireEvent.click(cancel());
    await waitFor(() => expect(bubbles()).toHaveLength(0));
    return focused;
  }
  const box = () => screen.getByRole("textbox", { name: "Message" });

  it("gives the box the focus", async () => {
    await cancelled(cancel);
    await waitFor(() => expect(box()).toHaveFocus());
    expect(box()).not.toBeDisabled();
  });

  it("leaves a focus that is elsewhere", async () => {
    // Another control on the page, outside the task's own parts.
    const other = document.createElement("button");
    other.textContent = "Elsewhere";
    document.body.append(other);
    try {
      const elsewhere = await cancelled(() => other);
      await act(() => Promise.resolve());
      expect(elsewhere).toHaveFocus();
      expect(box()).not.toHaveFocus();
    } finally {
      other.remove();
    }
  });
});
