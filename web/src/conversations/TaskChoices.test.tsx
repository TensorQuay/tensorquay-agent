import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import type { Conversation } from "../protocol/generated/api";
import { conversationId, runId } from "../test/frames";
import { templates } from "../test/templates";
import { emptyTranscript } from "../transcript/reducer";

import { TaskChoices } from "./TaskChoices";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn(), replace: vi.fn() }),
  usePathname: () => "/",
}));

const conversation: Conversation = {
  id: conversationId,
  owner_id: conversationId,
  title: "Quarterly report",
  model_route: "gpt",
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
  reasoning_level: null,
};

const model = (
  name: string,
  display: string,
  reasoning: { allowed: string[]; default: string } | null,
) => ({
  name,
  model: name,
  display_name: display,
  protocol: "openai_responses",
  context_window: null,
  runs_on: { where: "hosted", provider: null },
  vision: false,
  reasoning,
});
const MODELS = [
  model("gpt", "GPT", {
    allowed: ["low", "medium", "high"],
    default: "medium",
  }),
  model("small", "Small", { allowed: ["minimal", "low"], default: "low" }),
  model("wide", "Wide", { allowed: ["low", "high", "max"], default: "low" }),
  model("plain", "Plain", null),
];

const fetch = vi.fn<typeof globalThis.fetch>();
beforeEach(() => {
  fetch.mockReset();
  vi.stubGlobal("fetch", fetch);
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

function header(shown: Conversation = conversation, working = false) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["templates"], templates);
  cache.setQueryData(["models"], { items: MODELS });
  const view = (task: Conversation, busy: boolean) => {
    const transcript = {
      ...emptyTranscript(),
      sandbox: "ready" as const,
      run: {
        id: busy ? runId : null,
        status: busy ? ("running" as const) : ("idle" as const),
      },
    };
    return (
      <QueryClientProvider client={cache}>
        <TaskChoices
          row={document.body}
          conversation={task}
          transcript={transcript}
        />
      </QueryClientProvider>
    );
  };
  const { rerender } = render(view(shown, working));
  /** The same header shown again: another task, or a run going. */
  return (task: Conversation, busy = false) => rerender(view(task, busy));
}

const sent = (call = 0) => {
  const [url, options] = fetch.mock.calls[call] ?? [];
  expect(url).toBe(`/api/v1/conversations/${conversationId}`);
  expect(options?.method).toBe("PATCH");
  return JSON.parse(options?.body as string) as unknown;
};

describe("WEB-U-701 the task header's Thinking choice", () => {
  it("shows the level in force beside the model and environment, and saves a new one", async () => {
    fetch.mockResolvedValue(
      Response.json({ ...conversation, reasoning_level: "high" }),
    );
    header();
    const group = screen.getByRole("group", { name: "Model and environment" });
    const thinking = within(group).getByRole("button", {
      name: "Thinking: Medium",
    });
    fireEvent.click(thinking);
    fireEvent.click(screen.getByRole("menuitemradio", { name: "High" }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Thinking: High" }),
      ).toBeVisible(),
    );
    expect(sent()).toEqual({ reasoning_level: "high" });
  });

  it("goes back to the model's default with null", async () => {
    fetch.mockResolvedValue(
      Response.json({ ...conversation, reasoning_level: null }),
    );
    header({ ...conversation, reasoning_level: "high" });
    fireEvent.click(screen.getByRole("button", { name: "Thinking: High" }));
    fireEvent.click(
      screen.getByRole("menuitemradio", { name: "Medium (default)" }),
    );
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Thinking: Medium" }),
      ).toBeVisible(),
    );
    expect(sent()).toEqual({ reasoning_level: null });
  });

  it("is muted during a run, saying why", () => {
    header(conversation, true);
    const thinking = screen.getByRole("button", { name: /^Thinking: Medium/ });
    expect(thinking).toHaveAttribute("aria-disabled", "true");
    expect(thinking).toHaveAccessibleDescription(
      "Stop the current run before changing how much the agent thinks.",
    );
    fireEvent.click(thinking);
    expect(screen.queryByRole("menu")).toBeNull();
    expect(fetch).not.toHaveBeenCalled();
  });

  it("is muted when the agent profile sets it", () => {
    header({
      ...conversation,
      reasoning_level: "high",
      profile: {
        id: "0195d8c0-0000-7000-8000-0000000000e1",
        version: 1,
        name: "reviewer",
        display_name: "Reviewer",
        sets: ["reasoning_level"],
      },
    });
    const thinking = screen.getByRole("button", { name: /^Thinking: High/ });
    expect(thinking).toHaveAttribute("aria-disabled", "true");
    expect(thinking).toHaveAccessibleDescription(
      "Set by the agent profile Reviewer",
    );
    // The profile sets only the level: the model stays the person's to change.
    expect(
      screen.getByRole("button", { name: /^Model: GPT/ }),
    ).not.toHaveAttribute("aria-disabled", "true");
  });

  it("isn't there for a model without levels", () => {
    header({ ...conversation, model_route: "plain" });
    expect(screen.queryByRole("button", { name: /^Thinking/ })).toBeNull();
  });

  it("says a refused level isn't offered any more", async () => {
    fetch.mockResolvedValue(
      Response.json(
        {
          error: {
            code: "invalid_request",
            message: "invalid request",
            retryable: false,
            details: [
              { field: "reasoning_level", reason: "level_not_allowed" },
            ],
          },
        },
        { status: 400 },
      ),
    );
    header();
    fireEvent.click(screen.getByRole("button", { name: "Thinking: Medium" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "High" }));
    expect(
      await screen.findByText(
        "This model doesn't offer that level any more. Choose another.",
      ),
    ).toBeVisible();
  });
});

describe("WEB-U-702 changing the model", () => {
  it("keeps the level silently when the new model has it", async () => {
    fetch.mockResolvedValue(
      Response.json({
        ...conversation,
        model_route: "wide",
        reasoning_level: "high",
      }),
    );
    header({ ...conversation, reasoning_level: "high" });
    fireEvent.click(screen.getByRole("button", { name: /^Model: GPT/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /^Wide/ }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: /^Model: Wide/ }),
      ).toBeVisible(),
    );
    expect(sent()).toEqual({ route: "wide" });
    expect(
      screen.getByRole("button", { name: "Thinking: High" }),
    ).toBeVisible();
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
  });

  it("goes back to the new model's default, and one line says so", async () => {
    fetch.mockResolvedValue(
      Response.json({
        ...conversation,
        model_route: "small",
        reasoning_level: null,
      }),
    );
    header({ ...conversation, reasoning_level: "high" });
    fireEvent.click(screen.getByRole("button", { name: /^Model: GPT/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /^Small/ }));
    expect(
      await screen.findByText(
        "Thinking is back to Low, the default for Small.",
      ),
    ).toBeVisible();
    expect(screen.getByRole("button", { name: "Thinking: Low" })).toBeVisible();
    // In the row under the header, where nothing lies under it (WEB-U-712).
    const said = screen.getByText(/Thinking is back to/);
    expect(said.closest(".choices-reset")).not.toBeNull();
    expect(said.closest(".choices-notice, .conversation-bar")).toBeNull();
    // The next choice of a level takes the line away.
    fetch.mockResolvedValue(
      Response.json({
        ...conversation,
        model_route: "small",
        reasoning_level: "minimal",
      }),
    );
    fireEvent.click(screen.getByRole("button", { name: "Thinking: Low" }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: "Minimal" }));
    await waitFor(() =>
      expect(screen.queryByText(/Thinking is back to/)).toBeNull(),
    );
  });

  it("says nothing when the task was on the default anyway", async () => {
    fetch.mockResolvedValue(
      Response.json({ ...conversation, model_route: "small" }),
    );
    header();
    fireEvent.click(screen.getByRole("button", { name: /^Model: GPT/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /^Small/ }));
    await waitFor(() =>
      expect(
        screen.getByRole("button", { name: "Thinking: Low" }),
      ).toBeVisible(),
    );
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
  });

  it("takes the choice away, with no line, for a model without levels", async () => {
    fetch.mockResolvedValue(
      Response.json({
        ...conversation,
        model_route: "plain",
        reasoning_level: null,
      }),
    );
    header({ ...conversation, reasoning_level: "high" });
    fireEvent.click(screen.getByRole("button", { name: /^Model: GPT/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /^Plain/ }));
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /^Thinking/ })).toBeNull(),
    );
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
  });
});

// Found in review on 21 Dec 2026: the line sat over the person's own message under the header and never went.
describe("WEB-U-702 the line about the level going back", () => {
  async function switched() {
    fetch.mockResolvedValue(
      Response.json({
        ...conversation,
        model_route: "small",
        reasoning_level: null,
      }),
    );
    const show = header({ ...conversation, reasoning_level: "high" });
    fireEvent.click(screen.getByRole("button", { name: /^Model: GPT/ }));
    fireEvent.click(screen.getByRole("menuitemradio", { name: /^Small/ }));
    expect(
      await screen.findByText(
        "Thinking is back to Low, the default for Small.",
      ),
    ).toBeVisible();
    return show;
  }
  const after = {
    ...conversation,
    model_route: "small",
    reasoning_level: null,
  };

  it("closes with its button", async () => {
    await switched();
    fireEvent.click(screen.getByRole("button", { name: "Close" }));
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
  });

  it("goes once the next message starts a run, and stays gone after it", async () => {
    const show = await switched();
    show(after, true);
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
    show(after, false);
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
  });

  it("isn't shown on another task", async () => {
    const show = await switched();
    show({ ...after, id: "00000000-0000-4000-8000-0000000000aa" });
    expect(screen.queryByText(/Thinking is back to/)).toBeNull();
  });
});
