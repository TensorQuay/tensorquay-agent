import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { NewConversation } from "../conversations/NewConversation";
import { TaskChoices } from "../conversations/TaskChoices";
import type { Conversation } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { openTaskChoices } from "../test/start-choices";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { emptyTranscript } from "./reducer";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  usePathname: () => "/",
}));

const models = {
  items: ["local", "cloud"].map((name) => ({
    name,
    model: `${name}-model`,
    protocol: "openai_chat" as const,
    display_name: null,
    verified: null,
    context_window: 32768,
    vision: false,
    native_tools: true,
    runs_on: { where: "hosted" as const, provider: null },
    description: null,
    reasoning: null,
  })),
};
const conversation: Conversation = {
  id: conversationId,
  owner_id: conversationId,
  title: "Night watch",
  model_route: "deleted",
  template: "workstation",
  pinned: false,
  title_source: "person",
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
/** A write the gateway refuses because the model is gone. */
const refused = () =>
  ({
    execute: () =>
      Promise.reject(new ApiError(409, "model_gone", "Private diagnostic")),
  }) as never;

function show(page: React.ReactNode) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false, staleTime: Infinity } },
  });
  cache.setQueryData(["templates"], templates);
  cache.setQueryData(["models"], models);
  shellData(cache);
  const again = vi.spyOn(cache, "invalidateQueries");
  render(<QueryClientProvider client={cache}>{page}</QueryClientProvider>);
  return (key: string) =>
    again.mock.calls.some(([filter]) => filter?.queryKey?.[0] === key);
}

beforeEach(() => {
  vi.stubGlobal(
    "EventSource",
    class extends EventTarget {
      close() {
        return undefined;
      }
    },
  );
  vi.stubGlobal(
    "fetch",
    vi.fn(() => Promise.reject(new TypeError("no network"))),
  );
});
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

// WEB-U-783 (GW-I-613, GW-I-615): a model deleted by an administrator is called that, never "you don't have access".
describe("WEB-U-783 a model that was deleted", () => {
  it("says so on a task, keeps the message, and reads the models and the task again", async () => {
    vi.spyOn(api, "message").mockReturnValue(refused());
    const readAgain = show(<LiveConversation conversation={conversation} />);
    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "Anything new?" } });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    await waitFor(() => {
      expect(
        screen
          .getAllByRole("alert")
          .map((alert) => alert.textContent)
          .join(" "),
      ).toContain(
        "This task's model was deleted. Choose another model, then send your message again.",
      );
    });
    expect(box).toHaveValue("Anything new?");
    expect(document.body).not.toHaveTextContent("Private diagnostic");
    // A profile that set the model no longer holds the task to it (GW-I-616): the task's own read says so.
    expect(readAgain("conversation")).toBe(true);
    expect(readAgain("models")).toBe(true);
  });

  it("says so when it is chosen for a task from a list read before", async () => {
    vi.spyOn(api, "updateConversation").mockReturnValue(refused());
    const readAgain = show(
      <TaskChoices
        conversation={{ ...conversation, model_route: "local" }}
        row={document.body}
        transcript={{
          ...emptyTranscript(),
          sandbox: "ready",
          run: { id: null, status: "idle" },
        }}
      />,
    );
    await openTaskChoices();
    fireEvent.click(
      await screen.findByRole("button", { name: "Model: Local model" }),
    );
    fireEvent.click(
      await screen.findByRole("menuitemradio", { name: /Cloud model/ }),
    );
    expect(await screen.findByRole("alert")).toHaveTextContent(
      "This model isn't there any more. Choose another model.",
    );
    expect(readAgain("models")).toBe(true);
  });

  it("says so on New task, where no task has lost anything yet", async () => {
    vi.spyOn(api, "createConversation").mockReturnValue(refused());
    const readAgain = show(<NewConversation />);
    fireEvent.change(await screen.findByRole("textbox", { name: "Message" }), {
      target: { value: "Watch the orders" },
    });
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(
      "This model isn't there any more. Choose another model.",
    );
    expect(alert).not.toHaveTextContent("This task's model");
    expect(readAgain("models")).toBe(true);
  });

  // Found on 28 Dec 2026 (WEB-E2E-374): asked for another model, the person had a picker that wouldn't open, as the
  // one chosen was no longer in its list: a task whose model was deleted couldn't go on.
  it("lets another be chosen on the task, whose own is in no list any more", async () => {
    const change = vi.spyOn(api, "updateConversation").mockReturnValue({
      execute: () => Promise.resolve({ ...conversation, model_route: "cloud" }),
    } as never);
    show(
      <TaskChoices
        conversation={conversation}
        row={document.body}
        transcript={{
          ...emptyTranscript(),
          sandbox: "ready",
          run: { id: null, status: "idle" },
        }}
      />,
    );
    await openTaskChoices();
    const model = await screen.findByRole("button", {
      name: "Model: Model unavailable",
    });
    expect(model).not.toHaveAttribute("aria-disabled");
    fireEvent.click(model);
    expect(
      await screen.findAllByRole("menuitemradio", { checked: false }),
    ).toHaveLength(2);
    fireEvent.click(screen.getByRole("menuitemradio", { name: /Cloud model/ }));
    expect(change).toHaveBeenCalledExactlyOnceWith(conversation.id, {
      route: "cloud",
    });
  });

  it("lets another environment be chosen on a task whose own is no longer offered", async () => {
    show(
      <TaskChoices
        conversation={{
          ...conversation,
          model_route: "local",
          template: "taken-away",
        }}
        row={document.body}
        transcript={{
          ...emptyTranscript(),
          sandbox: "ready",
          run: { id: null, status: "idle" },
        }}
      />,
    );
    await openTaskChoices();
    const environment = await screen.findByRole("button", {
      name: /^Environment: /,
    });
    expect(environment).not.toHaveAttribute("aria-disabled");
    fireEvent.click(environment);
    expect(
      (await screen.findAllByRole("menuitemradio", { checked: false })).length,
    ).toBeGreaterThan(0);
  });
});
