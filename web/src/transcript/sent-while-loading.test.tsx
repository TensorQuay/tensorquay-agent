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
import type { Conversation, QueuedMessage } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { emptyTranscript } from "./reducer";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
      email: "me@example.invalid",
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
  run_status: "running",
};
const TEXT = "Also list the tests.";
/** The waiting block's line of `text` (design note waiting-messages: the person's words alone). */
const line = (text: string) =>
  screen.getAllByRole("listitem").find((item) => item.textContent === text);
const mine: QueuedMessage = {
  id: "7",
  text: TEXT,
  attachments: [],
  author: { id: ME, email: "me@example.invalid" },
  created_at: "2026-01-01T00:00:00Z",
  state: "held",
};
type List = { items: QueuedMessage[] };

/** The gateway's answer to a message. */
const accepted = (id: string, held: boolean) =>
  ({
    execute: () =>
      Promise.resolve({
        accepted: true,
        conversation_id: conversationId,
        message_id: id,
        held,
        executionStatus: "completed",
      }),
  }) as unknown as ReturnType<typeof api.message>;

/** Opens the task, still loading, and sends TEXT; the gateway's later reads of its list answer `later`. */
async function sendWhileLoading(later: () => Promise<List>, held = true) {
  const list = vi
    .spyOn(api, "queuedMessages")
    .mockResolvedValueOnce({ items: [] })
    .mockImplementation(later);
  vi.spyOn(api, "message").mockReturnValue(accepted("7", held));
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  render(
    <QueryClientProvider client={cache}>
      <LiveConversation conversation={conversation} />
    </QueryClientProvider>,
  );
  await waitFor(() => expect(list).toHaveBeenCalledOnce());
  const box = screen.getByRole("textbox", { name: "Message" });
  fireEvent.change(box, { target: { value: TEXT } });
  fireEvent.keyDown(box, { key: "Enter" });
  await waitFor(() => expect(box).toHaveValue(""));
  await act(() => new Promise((done) => setTimeout(done, 20)));
  return list;
}
const lines = () => {
  const list = screen.queryByRole("list", {
    name: "Messages waiting for the agent",
  });
  return list ? within(list).queryAllByRole("listitem").length : 0;
};

beforeEach(() => {
  // The stream is open and its replay isn't through: no message.queue frame has come (they follow the replay).
  vi.mocked(useTranscript).mockReturnValue({
    transcript: emptyTranscript(),
    connection: "live",
  });
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
});
afterEach(() => vi.restoreAllMocks());

// A message sent to a working task while its page loads was accepted, the box emptied, and nothing on the page showed
// it until the history was there (3.4 s on a slow link): people send it again.
describe("WEB-U-610 a message held while the task's page loads shows at once", () => {
  it("is listed as waiting without a message.queue frame, once, as the gateway then has it", async () => {
    const list = await sendWhileLoading(() =>
      Promise.resolve({ items: [mine] }),
    );
    expect(line(TEXT)).toBeVisible();
    expect(lines()).toBe(1);
    expect(list).toHaveBeenCalledTimes(2);
    expect(screen.queryByRole("article", { name: "Your message" })).toBeNull();
  });

  it.each([
    ["is slow", () => new Promise<List>(() => undefined)],
    ["fails", () => Promise.reject(new Error("offline"))],
  ])("is listed while the gateway's list %s", async (_, later) => {
    await sendWhileLoading(later);
    expect(line(TEXT)).toBeVisible();
    expect(lines()).toBe(1);
  });

  it("is on the page at every moment between its bubble and its line", async () => {
    let gone = 0;
    let seen = false;
    const watch = new MutationObserver(() => {
      const there = document.body.textContent.includes(TEXT);
      if (there) seen = true;
      else if (seen) gone += 1;
    });
    watch.observe(document.body, {
      childList: true,
      subtree: true,
      characterData: true,
    });
    await sendWhileLoading(() => Promise.resolve({ items: [mine] }));
    watch.disconnect();
    expect(seen).toBe(true);
    expect(gone).toBe(0);
  });

  it("lists a second message after the first, while the gateway's list is slow", async () => {
    await sendWhileLoading(() => new Promise<List>(() => undefined));
    vi.spyOn(api, "message").mockReturnValue(accepted("8", true));
    const box = screen.getByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "And the docs." } });
    fireEvent.keyDown(box, { key: "Enter" });
    await waitFor(() => expect(line("And the docs.")).toBeVisible());
    expect(line(TEXT)).toBeVisible();
    expect(lines()).toBe(2);
  });

  it("goes when the gateway's list says it went out meanwhile", async () => {
    await sendWhileLoading(() =>
      Promise.resolve({ items: [{ ...mine, state: "sent" }] }),
    );
    expect(lines()).toBe(0);
  });

  it("lists nothing for a message that isn't held", async () => {
    await sendWhileLoading(() => new Promise<List>(() => undefined), false);
    expect(lines()).toBe(0);
    expect(
      screen.getByRole("article", { name: "Your message" }),
    ).toHaveTextContent(TEXT);
  });
});
