import {
  QueryClient,
  QueryClientProvider,
  useQuery,
} from "@tanstack/react-query";
import {
  act,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { MessageResult } from "../api/action";
import { api } from "../api/client";
import { ApiError } from "../api/error";
import { keepAnswered } from "../conversations/answered";
import type { Conversation } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { emptyTranscript } from "./reducer";
import type { Transcript } from "./types";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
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

const REASON =
  "You can no longer edit this workspace, so this task can't run here. Ask the workspace's owner for Can edit.";
const open: Conversation = {
  id: conversationId,
  owner_id: conversationId,
  title: "Prices",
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
const lost: Conversation = { ...open, cannot_run: "workspace_edit_required" };

/** A message's action whose answer is `execute`'s. */
const sent = (execute: () => Promise<MessageResult>) =>
  ({ execute }) as unknown as ReturnType<typeof api.message>;

let cache: QueryClient;
const running = (status: Transcript["run"]["status"]) => {
  const transcript = emptyTranscript();
  vi.mocked(useTranscript).mockReturnValue({
    transcript: {
      ...transcript,
      sandbox: "ready",
      run: { ...transcript.run, status },
    },
    connection: "live",
  });
};

/** The task's page as its own read feeds it. */
function Page() {
  const task = useQuery({
    queryKey: ["conversation", conversationId],
    queryFn: ({ signal }) => api.conversation(conversationId, signal),
    staleTime: 30_000,
  });
  return task.data ? <LiveConversation conversation={task.data} /> : null;
}
function page(first: Conversation) {
  cache = new QueryClient();
  cache.setQueryData(["conversation", conversationId], first);
  cache.setQueryData(["templates"], templates);
  cache.setQueryData(["models"], { items: [] });
  shellData(cache);
  const shown = (
    <QueryClientProvider client={cache}>
      <Page />
    </QueryClientProvider>
  );
  const { rerender } = render(shown);
  return () =>
    rerender(
      <QueryClientProvider client={cache}>
        <Page />
      </QueryClientProvider>,
    );
}
/** The sentence above the message box, not the one under a message that wasn't sent. */
const above = () =>
  [
    ...document.querySelectorAll(".conversation-page > .composer-reason"),
  ].filter((item) => item.textContent === REASON);
function send(text: string) {
  const form = screen.getByRole("form", { name: "Message composer" });
  fireEvent.change(within(form).getByRole("textbox", { name: "Message" }), {
    target: { value: text },
  });
  fireEvent.click(within(form).getByRole("button", { name: "Send" }));
}

beforeEach(() => {
  running("idle");
  vi.spyOn(api, "keyUses").mockResolvedValue({ items: [], next: null });
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
});
afterEach(() => {
  cache.clear();
  cache.unmount();
  vi.restoreAllMocks();
});

// WEB-U-628 (backs GW-I-461): a task whose person lost "Can edit" says so above its message box, and stops saying it.
describe("WEB-U-628 a task that can't run says why above the message box", () => {
  it("says it on a page that opens so, and nothing on any other task's", async () => {
    page(lost);
    await waitFor(() => expect(above()).toHaveLength(1));
    cache.setQueryData(["conversation", conversationId], open);
    await waitFor(() => expect(above()).toHaveLength(0));
  });

  it("says it once the run going is ended, without a reload", async () => {
    const read = vi.spyOn(api, "conversation").mockResolvedValue(lost);
    running("running");
    const again = page(open);
    expect(above()).toHaveLength(0);
    expect(read).not.toHaveBeenCalled();
    running("cancelled");
    again();
    act(() => {
      cache.setQueryData(["conversation", conversationId], { ...open });
    });
    await waitFor(() => expect(above()).toHaveLength(1));
  });

  it("says it once a message is refused, and no more once one is taken", async () => {
    const read = vi.spyOn(api, "conversation").mockResolvedValue(lost);
    // One action, as a retry of the same text has (its key is reused): refused, then taken.
    const execute = vi
      .fn<() => Promise<MessageResult>>()
      .mockRejectedValueOnce(
        new ApiError(403, "workspace_edit_required", "No."),
      )
      .mockResolvedValue({
        accepted: true,
        conversation_id: conversationId,
        message_id: "1",
        held: false,
        executionStatus: "delivered",
      });
    vi.spyOn(api, "message").mockReturnValue(sent(execute));
    page(open);
    send("add the chairs");
    await waitFor(() => expect(above()).toHaveLength(1));

    await waitFor(() => expect(cache.isFetching()).toBe(0));
    expect(above()).toHaveLength(1);

    read.mockResolvedValue(open);
    send("add the chairs");
    await waitFor(() => expect(above()).toHaveLength(0));
    expect(execute).toHaveBeenCalledTimes(2);
  });

  it("keeps it when the task is renamed, whose answer doesn't say it", async () => {
    page(lost);
    await waitFor(() => expect(above()).toHaveLength(1));
    act(() => {
      keepAnswered(cache, { ...open, title: "Chairs" });
    });
    await waitFor(() =>
      expect(
        cache.getQueryData<Conversation>(["conversation", conversationId])
          ?.title,
      ).toBe("Chairs"),
    );
    expect(above()).toHaveLength(1);
  });
});
