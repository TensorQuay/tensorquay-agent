import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
} from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { NewConversation } from "../conversations/NewConversation";
import { templates } from "../test/templates";
import { fakeGateway, me } from "../test/workspaces";
import { UNSENT_KEY } from "../unsent/boxes";

vi.mock("next/navigation", () => ({
  useRouter: () => ({ push: vi.fn() }),
  usePathname: () => "/",
}));

const ANA = me;
const BEN = {
  ...me,
  id: "0195d8c0-0000-7000-8000-0000000000b2",
  email: "ben@example.invalid",
};
const NOTE = "Salaries for next year: not for the others.";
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
const reload = vi.fn();
let who: { id: string; email: string };

beforeEach(() => {
  who = ANA;
  sessionStorage.clear();
  reload.mockReset();
  const { href, origin, pathname, search } = window.location;
  vi.stubGlobal("location", { href, origin, pathname, search, reload });
  vi.stubGlobal(
    "EventSource",
    class extends EventTarget {
      readyState = 0;
      close = () => undefined;
    },
  );
  const gateway = fakeGateway({
    "GET /api/v1/auth/me": () => Response.json(who),
    "GET /api/v1/models": () => Response.json({ items: [route] }),
    "GET /api/v1/templates": () => Response.json(templates),
    "GET /api/v1/workspaces": () => Response.json({ items: [] }),
  });
  vi.stubGlobal("fetch", (input: string, init?: RequestInit) =>
    gateway.fetch(input, init),
  );
});
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

const settle = () =>
  act(() => new Promise<void>((done) => setTimeout(done, 50)));
const fresh = () =>
  new QueryClient({ defaultOptions: { queries: { retry: false } } });
const newTask = (cache: QueryClient) =>
  render(
    <QueryClientProvider client={cache}>
      <NewConversation />
    </QueryClientProvider>,
  );
const box = () => screen.findByRole("textbox", { name: "Message" });
const kept = () =>
  Object.values(
    JSON.parse(sessionStorage.getItem(UNSENT_KEY) ?? "{}") as Record<
      string,
      { account: string; text: string }
    >,
  ).map(({ account, text }) => [account, text]);
/** The session is read again, as it is when the window is looked at: who it belongs to is the answer. */
async function readAgain(cache: QueryClient) {
  void cache.refetchQueries({ queryKey: ["session"] });
  await settle();
}

// TEST: WEB-U-657
describe("WEB-U-657 another tab has signed in as someone else", () => {
  it("loads the page anew and leaves nothing of the first person's for the second", async () => {
    const cache = fresh();
    const page = newTask(cache);
    fireEvent.change(await box(), { target: { value: NOTE } });
    who = BEN;
    await readAgain(cache);
    expect(reload).toHaveBeenCalledOnce();
    // Until the page has gone it stays Ana's: nothing on it becomes Ben's.
    expect(cache.getQueryData<typeof me>(["session"])?.id).toBe(ANA.id);
    // What keeps the text loads once the person begins to write: on a busy computer that takes longer than a moment.
    await waitFor(() => {
      fireEvent(window, new Event("pagehide"));
      expect(kept()).toEqual([[ANA.id, NOTE]]);
    });
    page.unmount();

    newTask(fresh());
    expect(await box()).toHaveValue("");
    await settle();
    expect(await box()).toHaveValue("");
    expect(reload).toHaveBeenCalledOnce();
    expect(kept().filter(([account]) => account === BEN.id)).toEqual([]);
  });

  it("stays as it is while the same person is signed in, and when nobody was known yet", async () => {
    const cache = fresh();
    newTask(cache);
    fireEvent.change(await box(), { target: { value: NOTE } });
    who = { ...ANA, email: "ana.new@example.invalid" };
    await readAgain(cache);
    expect(reload).not.toHaveBeenCalled();
    expect(await box()).toHaveValue(NOTE);
    expect(cache.getQueryData<typeof me>(["session"])?.email).toBe(who.email);
  });
});
