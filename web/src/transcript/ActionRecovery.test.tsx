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

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { conversationId, frame, ready, runId } from "../test/frames";
import { openTaskChoices } from "../test/start-choices";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
// These tests count the page's requests for a message; the held list and the session are read elsewhere (WEB-U-079).
vi.mock("./use-held", () => ({
  useHeldMessages: () => ({
    held: [],
    waiting: [],
    listed: null,
    dropped: [],
    notice: null,
    remove: vi.fn(),
    refresh: vi.fn(),
  }),
}));
vi.mock("../auth/use-session", () => ({
  useSession: () => ({ data: undefined }),
}));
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
const fetch = vi.fn<typeof globalThis.fetch>();
beforeEach(() => {
  fetch.mockReset().mockImplementation((url) =>
    Promise.resolve(
      Response.json(
        // A message's acceptance names it (GW-I-129); a cancel's doesn't.
        (url instanceof Request ? url.url : url.toString()).endsWith(
          "/messages",
        )
          ? {
              accepted: true,
              conversation_id: conversationId,
              message_id: "1",
              held: false,
            }
          : { accepted: true, conversation_id: conversationId },
        { status: 202 },
      ),
    ),
  );
  vi.stubGlobal("fetch", fetch);
  // The task's stored key uses, read at load (WEB-U-193): not one of the actions these tests count.
  vi.spyOn(api, "keyUses").mockResolvedValue({ items: [], next: null });
  // The task's refused sites, read at load (WEB-U-880): not one of the actions these tests count.
  vi.spyOn(api, "egressRefusals").mockResolvedValue({
    items: [],
    next: null,
    more: false,
  });
  // The workspace's top folder, which the empty page reads (WEB-U-152): not one of the actions these tests count.
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

/** The gateway's number for a new task's first message. */
const FIRST_ID = "7";
function page(initialMessage: string | null = null) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], {
    items: [
      {
        name: "local",
        model: "Local model",
        protocol: "openai_chat",
        context_window: null,
        runs_on: { where: "this_computer", provider: null },
        vision: false,
        reasoning: null,
      },
    ],
  });
  let transcript: Transcript = { ...emptyTranscript(), sandbox: "ready" };
  let opening: Transcript | undefined;
  vi.mocked(useTranscript).mockImplementation(() => ({
    transcript,
    connection: "live",
    ...(opening && { opening }),
  }));
  const element = () => (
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
  const view = render(element());
  return (next: Transcript, now?: Transcript) => {
    transcript = next;
    opening = now;
    view.rerender(element());
  };
}

describe("WEB-U-001 accepted action failure recovery", () => {
  it("does not invite another message when a reload finds queued work", () => {
    const update = page();
    update(
      apply(emptyTranscript(), {
        ...ready,
        sandbox: { ...ready.sandbox, state: "queued" },
        queue: { ahead: 0 },
      }),
    );
    expect(screen.queryByText(/Send a message to begin/)).toBeNull();
    expect(screen.getByRole("textbox", { name: "Message" })).toBeDisabled();
    expect(screen.getByLabelText("Run status")).toHaveTextContent(
      "Waiting for a free slot · next",
    );
  });

  // WEB-U-121: waiting only for the person's own idle sandbox to make room is starting, never a queue.
  it("WEB-U-121 says Starting… while the person's own idle sandbox makes room", async () => {
    const update = page("Start it");
    update(
      apply(emptyTranscript(), {
        ...ready,
        sandbox: { ...ready.sandbox, state: "queued" },
        queue: { ahead: 0, reason: "own_sandbox" },
      }),
    );
    expect(screen.getByLabelText("Run status")).toHaveTextContent("Starting…");
    expect(screen.queryByText(/free slot/)).toBeNull();
    await openTaskChoices();
    expect(
      screen.getByRole("button", { name: /^Model:/ }),
    ).toHaveAccessibleDescription(
      "Wait for the environment to start before changing the model.",
    );
  });

  it("shows accepted queue and wake progress before a user event is written", async () => {
    const update = page("Wait for a slot");
    const queued = apply(emptyTranscript(), {
      ...ready,
      sandbox: { ...ready.sandbox, state: "queued" },
      queue: { ahead: 2 },
    });
    update(queued);
    expect(screen.getByLabelText("Run status")).toHaveTextContent(
      "Waiting for a free slot · 2 ahead",
    );
    expect(screen.queryByRole("button", { name: "Sending" })).toBeNull();
    // The composer carries one queued message, the helper line.
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveAttribute(
      "placeholder",
      "Reply…",
    );
    // WEB-U-161 (a screen review before 17.0): the composer says what to do, not the state again.
    expect(screen.getByText("You can reply once it starts.")).toBeVisible();
    // The model and environment wait behind the header's Change.
    await openTaskChoices();
    const model = screen.getByRole("button", { name: /^Model:/ });
    expect(model).toHaveAttribute("aria-disabled", "true");
    expect(model).toHaveAccessibleDescription(
      "Wait for a free slot before changing the model.",
    );
    fireEvent.click(model);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(
      screen.getByRole("button", { name: /^Environment:/ }),
    ).toHaveAttribute("aria-disabled", "true");
    // WEB-U-161: the waiting is said once on the screen, above the message box (WEB-U-638); the message itself carries no "Queued" line.
    expect(
      screen.getByRole("article", { name: "Your message" }),
    ).not.toHaveTextContent("Queued");
    expect(
      screen
        .getAllByText(/Waiting for a free slot/)
        .filter((element) => !element.classList.contains("sr-only")),
    ).toHaveLength(1);
    expect(screen.queryByText(/queued/i)).toBeNull();
    const creating = apply(queued, {
      ...ready,
      sandbox: { ...ready.sandbox, state: "creating" },
    });
    update(creating);
    expect(screen.getByLabelText("Run status")).toHaveTextContent(
      /^Starting…$/,
    );
    expect(screen.queryAllByText("Sending…")).toHaveLength(0);
    const running = [
      frame(1, {
        type: "message.user",
        text: "Wait for a slot",
        attachments: [],
      }),
      frame(2, { type: "run.started", run_id: runId }),
      { ...ready, sandbox: { ...ready.sandbox, state: "busy" as const } },
    ].reduce(apply, creating);
    update(running);
    expect(screen.getByLabelText("Run status")).toHaveTextContent(/^Working…/);
    expect(
      screen.getAllByRole("article", { name: "Your message" }),
    ).toHaveLength(1);
    expect(screen.queryByText("Queued")).toBeNull();
  });

  it("keeps the same retry key after uncertain network delivery", async () => {
    // The page asks once more by itself (WEB-U-625).
    fetch
      .mockRejectedValueOnce(new Error("Lost response"))
      .mockRejectedValueOnce(new Error("Lost response"));
    page();
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
      target: { value: "Keep this message" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await within(
      screen.getByRole("article", { name: "Your message" }),
    ).findByText(/Not sent\. The connection was lost/);
    fireEvent.click(screen.getByRole("button", { name: "Retry message" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledTimes(3));
    await waitFor(() =>
      expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue(""),
    );
    expect(
      new Headers(fetch.mock.calls[0]?.[1]?.headers).get("idempotency-key"),
    ).toBe(
      new Headers(fetch.mock.calls[2]?.[1]?.headers).get("idempotency-key"),
    );
  });
  it("retains a failure that arrives before the accepted HTTP response", async () => {
    let accept: ((response: Response) => void) | undefined;
    fetch.mockImplementationOnce(
      () =>
        new Promise((resolve) => {
          accept = resolve;
        }),
    );
    const update = page();
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
      target: { value: "Keep the failed prompt" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => expect(fetch).toHaveBeenCalledOnce());
    update(
      apply(emptyTranscript(), {
        type: "error",
        code: "sandbox_failed",
        message: "Private diagnostic",
        retryable: true,
      }),
    );
    await act(() => {
      accept?.(
        Response.json(
          {
            accepted: true,
            conversation_id: conversationId,
            message_id: "1",
            held: false,
          },
          { status: 202 },
        ),
      );
      return Promise.resolve();
    });
    // A failed start (a pass over the pages before 17.0): what happened and the way on.
    expect(
      within(screen.getByRole("article", { name: "Your message" })).getByText(
        "Not sent. The task's environment couldn't be started. Send the message again; if it fails again, choose another environment or ask an administrator.",
      ),
    ).toBeVisible();
    expect(screen.queryByRole("button", { name: "Sending" })).toBeNull();
    // The gateway has it, and lists it on its card (WEB-U-637): the box has no second one.
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue("");
  });
  it.each([
    [
      "sandbox_failed",
      "The task's environment couldn't be started. Send the message again; if it fails again, choose another environment or ask an administrator.",
    ],
    [
      "runtime_start_failed",
      "The agent stopped while starting. Send a message to try again; if it happens again, ask an administrator to look for the reason in the server's log.",
    ],
    [
      "action_failed",
      "An action couldn't be completed. Send the message again in a moment.",
    ],
  ] as const)(
    "leaves Sending on %s, keeps the text in its place and gives a new retry key",
    async (code, copy) => {
      const update = page();
      fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
        target: { value: "Keep this message" },
      });
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await waitFor(() => expect(fetch).toHaveBeenCalledOnce());
      await waitFor(() =>
        expect(screen.getByRole("button", { name: "Sending" })).toBeDisabled(),
      );
      const failure = apply(
        { ...emptyTranscript(), sandbox: "failed" },
        {
          type: "error",
          code,
          message: "Internal sandbox startup detail.",
          retryable: true,
        },
      );
      update(failure);
      const notices = screen.getAllByText(`Not sent. ${copy}`);
      expect(notices).toHaveLength(2);
      for (const notice of notices) {
        expect(notice).toBeVisible();
        expect(notice.closest(".type-label")).toBeNull();
      }
      expect(screen.getByLabelText("Run status")).toHaveTextContent(
        `Not sent. ${copy}`,
      );
      expect(screen.queryByText(/The environment could not start/)).toBeNull();
      expect(screen.queryByText(/Internal sandbox/)).toBeNull();
      expect(screen.queryByRole("button", { name: "Sending" })).toBeNull();
      // The gateway keeps a message whose environment didn't start, and lists it on its card (WEB-U-637).
      expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue(
        code === "action_failed" ? "Keep this message" : "",
      );
      fireEvent.click(screen.getByRole("button", { name: "Retry message" }));
      await waitFor(() => expect(fetch).toHaveBeenCalledTimes(2));
      await waitFor(() =>
        expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue(
          "",
        ),
      );
      const keys = fetch.mock.calls.map(([, options]) =>
        new Headers(options?.headers).get("idempotency-key"),
      );
      expect(keys[0]).toMatch(/^[a-f0-9-]{36}$/);
      expect(keys[1]).not.toBe(keys[0]);
      update(
        apply(
          failure,
          frame(1, {
            type: "message.user",
            text: "Keep this message",
            attachments: [],
          }),
        ),
      );
      expect(screen.queryByText(/Not sent:/)).toBeNull();
      expect(
        screen.getAllByRole("article", { name: "Your message" }),
      ).toHaveLength(1);
    },
  );

  it("recovers the first prompt after navigation even when no event was written", () => {
    const update = page("A first message");
    expect(
      screen.getByRole("article", { name: "Your message" }),
    ).toHaveTextContent("Sending…");
    update(
      apply(emptyTranscript(), {
        type: "error",
        code: "action_failed",
        message: "The environment stopped before it was ready.",
        retryable: true,
      }),
    );
    expect(screen.queryAllByText("Sending…")).toHaveLength(0);
    expect(screen.getByRole("button", { name: "Retry message" })).toBeEnabled();
    expect(screen.getByRole("textbox", { name: "Message" })).toHaveValue(
      "A first message",
    );
  });
});

// WEB-U-617 (18.5.1): the history of a long task still loads, and the transcript's last run is an old one passing by.
describe("WEB-U-617 Stop while a task's history loads", () => {
  const going = "r-900";
  const old = apply(
    apply(emptyTranscript(), ready),
    frame(1, { type: "run.started", run_id: runId }),
  );
  const now: Transcript = {
    ...emptyTranscript(),
    sandbox: "busy",
    run: { id: null, status: "running" },
  };
  const stopped = () =>
    fetch.mock.calls
      .map(([url]) => (url instanceof Request ? url.url : url.toString()))
      .filter((url) => url.endsWith("/cancel"));
  const opened = (record: Partial<Conversation>) => {
    const read = vi
      .spyOn(api, "conversation")
      .mockResolvedValue({ ...conversation, ...record });
    const update = page();
    update(old, now);
    return { update, read };
  };
  const stop = () => screen.getByRole("button", { name: "Stop" });

  it("stops the run that the task's record names, never the one passing by, and says so until the history is in", async () => {
    const { update } = opened({ run_status: "running", run_id: going });
    expect(screen.getByLabelText("Run status")).toHaveTextContent(/^Working…$/);
    fireEvent.click(stop());
    await waitFor(() => {
      expect(stopped()).toEqual([expect.stringContaining(`/runs/${going}/`)]);
    });
    await waitFor(() => expect(stop()).toHaveAttribute("aria-busy", "true"));
    expect(stop()).toBeDisabled();
    // The history is in, with the next run already going: that one can be stopped.
    update(old);
    expect(stop()).toBeEnabled();
  });

  it("has Stop and the same words whichever way an old run ended", () => {
    const { update } = opened({});
    for (const type of ["run.completed", "run.cancelled"] as const) {
      update(apply(old, frame(2, { type, run_id: runId })), now);
      expect(stop()).toBeEnabled();
      expect(screen.getByLabelText("Run status")).toHaveTextContent(
        /^Working…$/,
      );
    }
  });

  it("stops nothing when no run goes any more", async () => {
    const { read } = opened({ run_status: "completed" });
    fireEvent.click(stop());
    await waitFor(() => expect(read).toHaveBeenCalledOnce());
    await waitFor(() => expect(stop()).toBeEnabled());
    expect(stopped()).toEqual([]);
    expect(screen.queryByRole("alert")).toBeNull();
  });

  // Found by the review of this fix: the run ended while Stop was on its way, and a waiting message started the next.
  it("can be pressed for the next run while the history still loads", async () => {
    const { update, read } = opened({ run_status: "running", run_id: going });
    fireEvent.click(stop());
    await waitFor(() => expect(stop()).toBeDisabled());
    await waitFor(() => expect(stopped()).toHaveLength(1));
    update(old, { ...now, run: { id: going, status: "running" } });
    expect(stop()).toBeDisabled();
    update(old, { ...now, run: { id: "r-901", status: "running" } });
    expect(stop()).toBeEnabled();
    read.mockResolvedValue({
      ...conversation,
      run_status: "running",
      run_id: "r-901",
    });
    fireEvent.click(stop());
    await waitFor(() => expect(stopped()).toHaveLength(2));
    expect(stopped()[1]).toContain("/runs/r-901/");
  });

  it("says why when the record can't be read, and can be pressed again", async () => {
    const { read } = opened({});
    read.mockRejectedValueOnce(new Error("The gateway could not be reached."));
    fireEvent.click(stop());
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "The gateway could not be reached.",
    );
    expect(stop()).toBeEnabled();
    expect(stopped()).toEqual([]);
  });

  it("asks nothing of the record once the history is in", async () => {
    const { update, read } = opened({ run_status: "running", run_id: going });
    update(old);
    fireEvent.click(stop());
    await waitFor(() => {
      expect(stopped()).toEqual([expect.stringContaining(`/runs/${runId}/`)]);
    });
    expect(read).not.toHaveBeenCalled();
  });
});

// TEST: WEB-U-590
// WEB-U-590: a message's Retry pressed from the keyboard goes once the retry starts; the composer's box takes the focus,
// in its kept form while the message is sent, not the page.
describe("WEB-U-590 a Retry that goes hands the focus to the box", () => {
  it("gives the box the focus while the retry is sent", async () => {
    // The page asks once more by itself after a lost answer (WEB-U-625): the message is offered again (Retry message)
    // only when that repeat is lost too.
    fetch
      .mockRejectedValueOnce(new Error("Lost response"))
      .mockRejectedValueOnce(new Error("Lost response"));
    page();
    fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
      target: { value: "Keep this message" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const retry = await screen.findByRole("button", { name: "Retry message" });
    fetch.mockImplementationOnce(() => new Promise<Response>(() => {}));
    retry.focus();
    fireEvent.click(retry);
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: "Retry message" }),
      ).toBeNull(),
    );
    const box = screen.getByRole("textbox", { name: "Message" });
    await waitFor(() => expect(box).toHaveFocus());
    expect(box).not.toBeDisabled();
  });
});
