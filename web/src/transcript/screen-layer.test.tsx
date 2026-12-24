import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation, ScreenNotices } from "../protocol/generated/api";
import { conversationId, frame, runId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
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
// The layer's code fails once, in this file's first test, then loads: a part that is there stays.
let broken = 1;
vi.mock("../screen/ScreenLayer", async (importOriginal) => {
  if (broken-- > 0)
    throw new Error("Failed to fetch dynamically imported module");
  return importOriginal();
});

const desktop = {
  name: "desktop",
  display_name: "Desktop",
  capabilities: ["shell", "desktop"],
  is_default: false,
  description: null,
  cpus: 2,
  memory_mib: 4096,
};
const task: Conversation = {
  id: conversationId,
  owner_id: ME,
  title: "Fill in the form",
  model_route: "local",
  template: "desktop",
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
const HELD: ScreenNotices = {
  items: [
    {
      kind: "screen.taken_over",
      by: { id: ME, name: "me@example.invalid" },
      at: "2026-01-01T00:00:30Z",
      after_seq: 3,
    },
  ],
};
const said = [
  frame(1, { type: "message.user", text: "Fill in the form", attachments: [] }),
  frame(2, { type: "run.started", run_id: runId }),
  frame(3, { type: "run.completed", run_id: runId }),
].reduce(apply, emptyTranscript());

beforeEach(() => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
  vi.spyOn(api, "queuedMessages").mockResolvedValue({
    items: [
      {
        id: "9",
        text: "I've signed in; carry on.",
        attachments: [],
        author: { id: ME, email: "me@example.invalid" },
        created_at: "2026-01-01T00:01:00Z",
        state: "held",
      },
    ],
  });
  vi.mocked(useTranscript).mockReturnValue({
    transcript: said,
    connection: "live",
  });
});
afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

function open() {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], { items: [...templates.items, desktop] });
  shellData(cache);
  cache.setQueryData(["models"], { items: [] });
  render(
    <QueryClientProvider client={cache}>
      <LiveConversation conversation={{ ...task, screen_notices: true }} />
    </QueryClientProvider>,
  );
}
const goes = async () =>
  (
    await screen.findByRole("region", { name: "Waiting to send" })
  ).querySelector(".waiting-goes");

// WEB-U-749: a Desktop's notices come with a layer of their own, later than the page. Until they have been read the page
// can't tell whether somebody holds the Desktop, so its message box must not say when a waiting message goes; and a layer
// that draws nothing itself says nothing where it fails.
describe("WEB-U-749 a Desktop's page before its notices are read", () => {
  it("shows no failure in the middle of the page when the layer can't load, and asks for it again by itself", async () => {
    vi.spyOn(api, "screenNotices").mockResolvedValue(HELD);
    open();
    expect(await goes()).toHaveAttribute("aria-hidden", "true");
    await act(() => vi.advanceTimersByTimeAsync(1_000));
    expect(screen.queryByText("This panel could not be displayed.")).toBeNull();
    expect(await goes()).toHaveAttribute("aria-hidden", "true");
    await act(() => vi.advanceTimersByTimeAsync(10_000));
    await waitFor(async () =>
      expect(await goes()).not.toHaveAttribute("aria-hidden"),
    );
    expect(await goes()).toHaveTextContent("when you hand back the desktop");
  });

  it("doesn't say when a waiting message goes until it knows who holds the desktop", async () => {
    const read = Promise.withResolvers<ScreenNotices>();
    const asked = vi.spyOn(api, "screenNotices").mockReturnValue(read.promise);
    open();
    expect(await goes()).toHaveAttribute("aria-hidden", "true");
    // Its layer is there, its notices aren't yet.
    await waitFor(() => expect(asked).toHaveBeenCalled());
    expect(await goes()).toHaveAttribute("aria-hidden", "true");
    read.resolve(HELD);
    await waitFor(async () =>
      expect(await goes()).not.toHaveAttribute("aria-hidden"),
    );
    expect(await goes()).toHaveTextContent("when you hand back the desktop");
  });
});
