import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import type { ReactNode } from "react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { readAgain } from "../test/read-again";
import { templates } from "../test/templates";
import { fakeGateway, me, stamp } from "../test/workspaces";

import { ConversationPage } from "./ConversationPage";
import { NewConversation } from "./NewConversation";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  usePathname: () => "/",
}));

const id = "0195d8c0-0000-7000-8000-0000000000aa";
const route = {
  name: "local",
  model: "local-model",
  protocol: "openai_chat",
  display_name: "Shop model",
  verified: null,
  context_window: 32768,
  vision: true,
  native_tools: true,
  runs_on: { where: "hosted", provider: null },
  description: null,
  reasoning: null,
};
/** The paths that a company's proxy answers with a 502 for now; every other one is the gateway's. */
let away: readonly string[] = [];
beforeEach(() => {
  away = [];
  vi.stubGlobal(
    "EventSource",
    class extends EventTarget {
      readyState = 0;
      close = () => undefined;
    },
  );
  const gateway = fakeGateway({
    "GET /api/v1/auth/me": () => Response.json(me),
    "GET /api/v1/models": () => Response.json({ items: [route] }),
    "GET /api/v1/templates": () => Response.json(templates),
    "GET /api/v1/workspaces": () => Response.json({ items: [] }),
    [`GET /api/v1/conversations/${id}`]: () =>
      Response.json({
        id,
        owner_id: me.id,
        title: "Workspace review",
        model_route: "local",
        template: "workstation",
        pinned: false,
        title_source: "message",
        backend: "docker",
        state: "active",
        created_at: stamp,
        updated_at: stamp,
        last_activity_at: stamp,
        workspace_id: "0195d8c0-0000-7000-8000-0000000000ff",
        mcp_servers: [],
        connectors: [],
        team: null,
      }),
  });
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) =>
    away.some((path) => input.startsWith(path))
      ? Promise.resolve(
          new Response("<h1>502 Bad Gateway</h1>", { status: 502 }),
        )
      : gateway.fetch(input, init),
  );
});
afterEach(() => vi.unstubAllGlobals());

const Task = () => <ConversationPage id={id} />;
function open(page: ReactNode) {
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(<QueryClientProvider client={cache}>{page}</QueryClientProvider>);
  return cache;
}
const alerts = () =>
  screen
    .queryAllByRole("alert")
    .map((alert) => alert.textContent)
    .filter(Boolean);

// Found on 16 Dec 2026 on the release's real-use case: once an open task stayed through a restart behind a proxy, two
// failures lay over the conversation ("Environments could not be loaded.", "The server had a problem."), though the page
// had both lists and the line "Reconnecting to the task…" had already said it.
describe("WEB-U-622 the model's and the environment's lists, read again without an answer", () => {
  it.each([
    ["an open task", Task],
    ["New task", NewConversation],
  ] as const)("keeps them, and covers nothing on %s", async (_, Page) => {
    const cache = open(<Page />);
    const model = await screen.findByRole("button", {
      name: "Model: Shop model",
    });
    const environment = await screen.findByRole("button", {
      name: "Environment: Workstation",
    });
    const box = await screen.findByRole("textbox", { name: "Message" });
    fireEvent.change(box, { target: { value: "Not sent yet" } });
    away = ["/api/v1/"];
    await readAgain(cache);
    for (const key of ["models", "templates", "session"])
      expect(cache.getQueryState([key])?.status).toBe("error");
    expect(alerts()).toEqual([]);
    expect(document.querySelector(".choices-notice")).toBeNull();
    expect(screen.queryByRole("button", { name: /Reload|Try again/ })).toBe(
      null,
    );
    expect(model).toHaveAccessibleName("Model: Shop model");
    expect(environment).toHaveAccessibleName("Environment: Workstation");
    expect(box).toHaveValue("Not sent yet");
  });

  // The list that never came has its row under the header; the other list isn't a failure in it. The row is outside the
  // header and nothing floats (WEB-U-712): there, it lay on the helpers' strip.
  it.each([
    ["models", "templates", "Environments could not be loaded. Try again."],
    ["templates", "models", "The server had a problem. Please try again."],
  ] as const)(
    "says nothing of the %s it has while the %s never came",
    async (kept, missing, words) => {
      away = [`/api/v1/${missing}`];
      const cache = open(<Task />);
      await waitFor(() => {
        expect(alerts()).toEqual([words]);
        expect(cache.getQueryState([kept])?.status).toBe("success");
      });
      away = ["/api/v1/"];
      await readAgain(cache);
      expect(cache.getQueryState([kept])?.status).toBe("error");
      expect(alerts()).toEqual([words]);
      expect(
        screen.getAllByRole("button", { name: /Reload|Try again/ }),
      ).toHaveLength(1);
      const row = screen.getByRole("button", { name: /Reload|Try again/ });
      expect(row.closest(".choices-failed")).toHaveTextContent(words);
      expect(row.closest(".conversation-bar")).toBeNull();
      expect(document.querySelector(".choices-notice")).toBeNull();
    },
  );

  it.each([
    ["an open task", Task, "models"],
    ["an open task", Task, "templates"],
    ["New task", NewConversation, "models"],
    ["New task", NewConversation, "templates"],
  ] as const)(
    "says on %s that it has no list of %s, and asks again",
    async (_, Page, list) => {
      away = [`/api/v1/${list}`];
      open(<Page />);
      await waitFor(() => expect(alerts()).toHaveLength(1));
      const again = screen.getByRole("button", { name: /Reload|Try again/ });
      away = [];
      fireEvent.click(again);
      await waitFor(() => expect(alerts()).toEqual([]));
      expect(
        await screen.findByRole("button", {
          name:
            list === "models"
              ? "Model: Shop model"
              : "Environment: Workstation",
        }),
      ).toBeVisible();
    },
  );
});
