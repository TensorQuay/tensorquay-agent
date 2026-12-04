import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { templates } from "../test/templates";
import { fakeGateway, me } from "../test/workspaces";

import { NewConversation } from "./NewConversation";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  usePathname: () => "/",
}));

afterEach(() => vi.unstubAllGlobals());

const route = (extra: object) => ({
  name: "local",
  display_name: null,
  model: "qwen3:4b",
  protocol: "openai_chat",
  description: null,
  context_window: 32768,
  vision: false,
  native_tools: true,
  runs_on: { where: "this_computer", provider: null },
  reasoning: null,
  verified: null,
  ...extra,
});

function start(person: object, model: object) {
  const gateway = fakeGateway({
    "GET /api/v1/auth/me": () => Response.json(person),
    "GET /api/v1/models": () => Response.json({ items: [model] }),
    "GET /api/v1/templates": () => Response.json(templates),
    "GET /api/v1/workspaces": () => Response.json({ items: [] }),
  });
  vi.stubGlobal("fetch", gateway.fetch);
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  cache.setQueryData(["session"], person);
  render(
    <QueryClientProvider client={cache}>
      <NewConversation />
    </QueryClientProvider>,
  );
}

const FAILED =
  "The model Qwen3:4b didn't pass its last check: a task with it may fail.";
const SILENT =
  "The model Qwen3:4b isn't answering right now: a task with it fails at once.";
const ASK = " Choose another model, or ask an administrator to check it.";

function noticeOf(line: HTMLElement): HTMLElement {
  const notice = line.closest(".start-notice");
  if (!(notice instanceof HTMLElement)) throw new Error("No notice");
  return notice;
}

// TEST: WEB-U-558
// The GA check of the published 18.3.2 (2 Dec 2026): a newcomer's only route, Ollama at localhost, failed its check;
// New task offered it with nothing said, and the first task failed 6 s later. The closed picker never says it
// (WEB-U-322), so New task says it before the first task, in the internet notice's form (WEB-U-153).
describe("WEB-U-558 New task says when the route a task would start on is failing", () => {
  it("gives an administrator the notice and Check it, which opens that route's check on Models", async () => {
    start(
      { ...me, role: "admin", internet: "some" },
      route({ verified: false }),
    );
    const notice = noticeOf(await screen.findByText(FAILED));
    expect(notice.querySelector("svg")).not.toBeNull();
    const check = within(notice).getByRole("link", { name: "Check it" });
    expect(check).toHaveAttribute("href", "/settings/models?check=local");
    expect(check).toHaveClass("button");
    expect(check).toHaveAttribute("data-variant", "ghost");
  });

  it("tells a member, who can't check it, to choose another model or ask, with no action", async () => {
    start({ ...me, internet: "some" }, route({ verified: false }));
    const notice = noticeOf(await screen.findByText(FAILED + ASK));
    expect(within(notice).queryByRole("link")).toBeNull();
  });

  it("says a server that didn't answer its latest call fails a task at once, before a failed check", async () => {
    start(
      { ...me, role: "admin", internet: "some" },
      route({ verified: false, answering: false }),
    );
    await screen.findByText(SILENT);
    expect(screen.queryByText(FAILED)).toBeNull();
  });

  it.each([
    ["passed its check", true],
    ["was never checked", null],
  ])("says nothing for a route that %s", async (_, verified) => {
    start({ ...me, role: "admin", internet: "some" }, route({ verified }));
    await screen.findByRole("textbox", { name: "Message" });
    expect(screen.queryByText(FAILED)).toBeNull();
    expect(screen.queryByRole("link", { name: "Check it" })).toBeNull();
  });
});
