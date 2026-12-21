import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { templates } from "../test/templates";
import { fakeGateway, me } from "../test/workspaces";

import { NewConversation } from "./NewConversation";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  usePathname: () => "/",
}));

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
/** Whether the database is gone: every read answers 503 store_unavailable, `unreachable`, as the gateway does. */
let gone = true;
beforeEach(() => {
  gone = true;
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
  });
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) =>
    gone
      ? Promise.resolve(
          Response.json(
            {
              error: {
                code: "store_unavailable",
                message: "event or account store is unavailable",
                retryable: true,
                reason: "unreachable",
              },
            },
            { status: 503, headers: { "retry-after": "1" } },
          ),
        )
      : gateway.fetch(input, init),
  );
});
afterEach(() => vi.unstubAllGlobals());

// WEB-U-676 (the database-stops design, D6): the app's first page, while /auth/me answers 503, said "Something went
// wrong. Please try again. Try again in 1 s." It says the server can't reach its database, with no countdown; once the
// database is back, Try again opens the page.
describe("WEB-U-676 the app's first page says the database can't be reached", () => {
  it("says why, then opens on Try again once the database answers", async () => {
    render(
      <QueryClientProvider
        client={
          new QueryClient({ defaultOptions: { queries: { retry: false } } })
        }
      >
        <NewConversation />
      </QueryClientProvider>,
    );
    const alert = await screen.findByRole("alert");
    expect(alert).toHaveTextContent(/can't reach its database/);
    expect(alert).not.toHaveTextContent(/Try again in|Something went wrong/);
    gone = false;
    fireEvent.click(screen.getByRole("button", { name: "Try again" }));
    expect(
      await screen.findByRole("button", { name: "Model: Shop model" }),
    ).toBeInTheDocument();
    expect(screen.queryByRole("alert")).toBeNull();
  });
});
