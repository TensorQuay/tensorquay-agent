import { readFileSync } from "node:fs";
import { join } from "node:path";

import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { api, ApiError } from "../api/client";
import type { Conversation, QueuedMessage } from "../protocol/generated/api";
import { conversationId } from "../test/frames";
import { sentBody } from "../test/sent-body";
import { templates } from "../test/templates";
import { shellData } from "../test/workspaces";

import { LiveConversation } from "./LiveConversation";
import { OptimisticMessage } from "./OptimisticMessage";
import { emptyTranscript } from "./reducer";
import { useTranscript } from "./use-transcript";

/** A dropped connection, or a tab older than an upgrade: the code that loads later doesn't come. */
vi.mock("./left-behind", () => {
  throw new Error("The code is gone");
});

vi.mock("./use-transcript", () => ({ useTranscript: vi.fn() }));
const ME = "0195d8c0-0000-7000-8000-0000000000a1";
vi.mock("../auth/use-session", () => ({
  useSession: () => ({
    data: {
      id: ME,
      role: "member",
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

const wrapper = ({ children }: { children: ReactNode }) => (
  <QueryClientProvider
    client={new QueryClient({ defaultOptions: { queries: { retry: false } } })}
  >
    {children}
  </QueryClientProvider>
);
afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
});

const TEXT = "Order 12 oak chairs.";
/** The task's page with one message of the person's own, and what it asks the gateway for. */
function page(
  stands: Pick<QueuedMessage, "state"> & { reason?: "sandbox_failed" },
) {
  const removed: string[] = [];
  const sent: string[] = [];
  let items: QueuedMessage[] = [
    {
      id: "3",
      text: TEXT,
      attachments: [],
      author: { id: ME, email: "me@example.invalid" },
      created_at: "2026-01-01T00:00:00Z",
      ...stands,
    },
  ];
  vi.spyOn(api, "queuedMessages").mockImplementation(() =>
    Promise.resolve({ items }),
  );
  vi.spyOn(api, "cancelQueuedMessage").mockImplementation((_, id) => {
    removed.push(id);
    items = items.filter((item) => item.id !== id);
    return Promise.resolve(undefined);
  });
  const running = stands.state === "held";
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) => {
    if (!input.endsWith("/messages"))
      return Promise.resolve(Response.json({ items: [] }));
    sent.push((sentBody(init?.body) as { text: string }).text);
    return Promise.resolve(
      Response.json(
        {
          accepted: true,
          conversation_id: conversationId,
          message_id: "7",
          held: running,
        },
        { status: 202 },
      ),
    );
  });
  vi.mocked(useTranscript).mockReturnValue({
    transcript: {
      ...emptyTranscript(),
      ...(stands.state === "waiting_for_slot" && {
        sandbox: "queued",
        queue: { ahead: 1 },
      }),
      ...(running && {
        sandbox: "busy",
        run: { id: "run-1", status: "running" },
      }),
    },
    connection: "live",
  });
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
  return { removed, sent };
}

describe("WEB-U-877 what only a refused message needs loads with it", () => {
  it("is in no static import of a task page's parts", () => {
    const later =
      /^(import|export) (?!type ).*from "\.{1,2}\/(.*\/)?(ModelRefusal|left-behind|use-held-attachments)"/m;
    for (const file of [
      "transcript/LiveConversation.tsx",
      "transcript/OptimisticMessage.tsx",
      "transcript/RefusedModel.tsx",
      "transcript/use-actions.ts",
      "transcript/use-held.ts",
      "files/use-attachments.ts",
    ])
      expect(
        readFileSync(join(process.cwd(), "src", file), "utf8"),
        file,
      ).not.toMatch(later);
  });

  it("says why in the refusal's own words when its code can't load", async () => {
    render(
      <OptimisticMessage
        text="Hello"
        failed
        message="This model can't be used."
        error={new ApiError(409, "model_settings_invalid", "Private")}
      />,
      { wrapper },
    );
    await waitFor(() => {
      expect(screen.getByRole("alert")).toHaveTextContent(
        "Not sent. This model can't be used.",
      );
    });
  });

  // Found by a reading on 28 Dec 2026, before it was released: with the removal in the late piece, a tab left open over an
  // upgrade could remove no waiting message, and Send again sent the words and left the old card for a second press.
  it.each([
    ["Cancel this message", { state: "waiting_for_slot" }, []],
    ["Dismiss", { state: "dropped", reason: "sandbox_failed" }, []],
    ["Send again", { state: "dropped", reason: "sandbox_failed" }, [TEXT]],
    [`Edit: ${TEXT}`, { state: "held" }, [`${TEXT} Now.`]],
  ] as const)(
    "%s reaches the gateway, once, when that code can't load",
    async (press, stands, goes) => {
      const { removed, sent } = page(stands);
      fireEvent.click(await screen.findByRole("button", { name: press }));
      if (stands.state === "held") {
        const box = screen.getByRole("textbox", { name: "Message" });
        fireEvent.change(box, { target: { value: `${TEXT} Now.` } });
        fireEvent.keyDown(box, { key: "Enter" });
      }
      await waitFor(() => {
        expect(sent).toEqual(goes);
        expect(removed).toEqual(["3"]);
      });
      await waitFor(() => {
        expect(screen.queryByRole("button", { name: press })).toBeNull();
      });
      expect(screen.queryByText("That didn't work. Try again.")).toBeNull();
      expect(sent).toEqual(goes);
      expect(removed).toEqual(["3"]);
    },
  );
});
