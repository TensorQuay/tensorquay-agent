import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import type { Conversation } from "../protocol/generated/api";
import { conversationId, frame, runId } from "../test/frames";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { apply, emptyTranscript } from "./reducer";
import { useTranscript } from "./use-transcript";

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
// The words' code is on its way until the test lets it come.
const line = vi.hoisted(() => Promise.withResolvers<undefined>());
vi.mock("../screen/desktop-words", async (importOriginal) => {
  await line.promise;
  return importOriginal();
});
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
// A finished run: a click on the desktop, a command, then the answer.
const finished = [
  frame(1, { type: "message.user", text: "Fill in the form", attachments: [] }),
  frame(2, { type: "run.started", run_id: runId }),
  frame(3, { type: "step.started", step: 1, attempt: 1 }),
  frame(4, {
    type: "tool.call",
    call_id: "call-click",
    name: "computer",
    arguments: { action: "click", ref: "e3" },
  }),
  frame(5, { type: "tool.start", call_id: "call-click" }),
  frame(6, { type: "tool.end", call_id: "call-click", status: "ok" }),
  frame(7, {
    type: "tool.result",
    call_id: "call-click",
    status: "ok",
    content: "Clicked e3.",
    target: { name: "Save", role: "button" },
  }),
  frame(8, {
    type: "tool.call",
    call_id: "call-read",
    name: "read_file",
    arguments: { path: "form.txt" },
  }),
  frame(9, { type: "tool.start", call_id: "call-read" }),
  frame(10, { type: "tool.end", call_id: "call-read", status: "ok" }),
  frame(11, { type: "step.started", step: 2, attempt: 1 }, 2),
  frame(12, { type: "text.delta", text: "The form is saved." }, 2),
  frame(13, { type: "run.completed", run_id: runId }),
].reduce(apply, emptyTranscript());

beforeEach(() => {
  vi.spyOn(api, "files").mockResolvedValue({
    path: "",
    items: [],
    next_after: null,
  });
  vi.spyOn(api, "queuedMessages").mockResolvedValue({ items: [] });
});
afterEach(() => vi.restoreAllMocks());

// WEB-U-754: while the Desktop tool's step words are on their way (a slow line), only the lines that need them wait. All
// of a Desktop task's steps used to, and the answer is a step's text: the page showed when it was answered, and no answer.
describe("WEB-U-754 a Desktop task whose step words are late", () => {
  it("shows the answer and every other step at once, and the desktop's own lines with their words", async () => {
    vi.mocked(useTranscript).mockReturnValue({
      transcript: finished,
      connection: "live",
    });
    const cache = new QueryClient({
      defaultOptions: { queries: { retry: false } },
    });
    cache.setQueryData(["templates"], {
      items: [...templates.items, desktop],
    });
    shellData(cache);
    cache.setQueryData(["models"], { items: [] });
    render(
      <QueryClientProvider client={cache}>
        <LiveConversation conversation={task} />
      </QueryClientProvider>,
    );
    expect(await screen.findByText("The form is saved.")).toBeVisible();
    const group = screen.getByRole("group", { name: "Activity" });
    const heading = group.querySelector(".activity-heading");
    if (!heading) throw new Error("The turn has no line for its work");
    const said = heading.textContent;
    fireEvent.click(heading);
    const labels = () =>
      [...group.querySelectorAll(".activity-label")].map(
        (label) => label.textContent,
      );
    expect(group.querySelectorAll(".activity-line")).toHaveLength(2);
    expect(labels()).toEqual(["Read form.txt"]);
    line.resolve(undefined);
    await waitFor(() =>
      expect(labels()).toEqual(["Clicked “Save”", "Read form.txt"]),
    );
    expect(group.querySelectorAll(".activity-line")).toHaveLength(2);
    expect(heading.textContent).toBe(said);
  });
});
