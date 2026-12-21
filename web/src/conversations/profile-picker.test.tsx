import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import type { Workspace } from "../protocol/generated/api";
import { profile } from "../test/profiles";
import { addFromPlus, openChoices } from "../test/start-choices";
import { templates } from "../test/templates";
import { fakeGateway, me, problem, task, workspace } from "../test/workspaces";
import { carriedFocusKey } from "../transcript/carried-focus";

import { NewConversation } from "./NewConversation";

/** Opens New task's Change panel, then finds a picker in it by name. */
async function pick(name: string) {
  await openChoices();
  return screen.findByRole("button", { name });
}

const push = vi.fn();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push }),
  usePathname: () => "/",
}));

const models = {
  items: ["local", "cloud"].map((name) => ({
    name,
    model: `${name}-model`,
    protocol: "openai_chat",
    display_name: null,
    verified: null,
    context_window: 32768,
    vision: false,
    native_tools: true,
    runs_on: { where: "hosted", provider: null },
    description: null,
    reasoning: null,
  })),
};
const team = profile("team", {
  display_name: "Team default",
  description: "Our shared setup",
  shared: true,
  model_route: "cloud",
  template: "minimal",
});
const notes = profile("notes", { display_name: "Notes only" });
const legacy = profile("legacy", {
  display_name: "Legacy",
  shared: true,
  usable: false,
  unusable_field: "template",
});
const created = task(
  "0195d8c0-0000-7000-8000-0000000000f1",
  "0195d8c0-0000-7000-8000-0000000000f1",
);

function start(
  create: () => Response | Promise<Response> = () =>
    Response.json(created, { status: 201 }),
  session: () => Response | Promise<Response> = () => Response.json(me),
  workspaces: Workspace[] = [],
) {
  const gateway = fakeGateway({
    "GET /api/v1/auth/me": session,
    "GET /api/v1/models": () => Response.json(models),
    "GET /api/v1/templates": () => Response.json(templates),
    "GET /api/v1/workspaces": () => Response.json({ items: workspaces }),
    "GET /api/v1/profiles": () =>
      Response.json({ items: [notes, team, legacy] }),
    "POST /api/v1/conversations": create,
    [`POST /api/v1/conversations/${created.id}/messages`]: () =>
      Response.json(
        {
          accepted: true,
          conversation_id: created.id,
          message_id: "1",
          held: false,
        },
        { status: 202 },
      ),
  });
  vi.stubGlobal("fetch", gateway.fetch);
  const cache = new QueryClient({
    defaultOptions: { queries: { retry: false } },
  });
  render(
    <QueryClientProvider client={cache}>
      <NewConversation />
    </QueryClientProvider>,
  );
  return Object.assign(gateway, { cache });
}
async function choose(name: RegExp) {
  // "+" adds the profile chip, its picker open at once (the UI standard's composer).
  await addFromPlus("Agent profile…");
  fireEvent.click(await screen.findByRole("menuitemradio", { name }));
}
function send(text: string) {
  fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
    target: { value: text },
  });
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
}
const createBody = (calls: { url: string; body: unknown }[]) =>
  calls.filter((call) => call.url === "/api/v1/conversations").at(-1)?.body;

afterEach(() => {
  vi.unstubAllGlobals();
  push.mockReset();
});

// ADR-0012: a new task can start from a profile, which fixes what it sets (WEB-U-050).
describe("WEB-U-050 the profile picker on New task", () => {
  it("offers None and the usable profiles only, with their descriptions", async () => {
    start();
    // "+" adds the profile chip, its picker open at once (the UI standard's composer).
    await addFromPlus("Agent profile…");
    const names = (await screen.findAllByRole("menuitemradio")).map(
      (item) => item.textContent,
    );
    expect(names).toEqual([
      "None",
      expect.stringContaining("Notes only"),
      expect.stringContaining("Team default"),
    ]);
    expect(names[2]).toContain("Our shared setup");
  });

  it("fixes the model and environment a profile sets, and sends the profile without them", async () => {
    const { calls } = start();
    await choose(/Team default/);
    const model = await pick("Model: Cloud model");
    expect(model).toHaveAttribute("aria-disabled", "true");
    expect(model).toHaveAccessibleDescription(
      "Set by the agent profile Team default",
    );
    expect(
      screen.getByRole("button", { name: "Environment: Minimal" }),
    ).toHaveAccessibleDescription("Set by the agent profile Team default");
    send("Hello");
    await waitFor(() => expect(push).toHaveBeenCalled());
    const body = createBody(calls);
    expect(body).toMatchObject({ profile: team.id });
    expect(body).not.toHaveProperty("model_route");
    expect(body).not.toHaveProperty("template");
  });

  it("leaves the pickers free when the profile sets neither", async () => {
    const { calls } = start();
    await choose(/Notes only/);
    expect(await pick("Model: Local model")).not.toHaveAttribute(
      "aria-disabled",
      "true",
    );
    send("Hello");
    await waitFor(() => expect(push).toHaveBeenCalled());
    expect(createBody(calls)).toMatchObject({
      profile: notes.id,
      model_route: "local",
      template: "workstation",
    });
  });

  it("reads profile_unusable in words and refreshes the profiles", async () => {
    const { calls } = start(() => problem(409, "profile_unusable"));
    await choose(/Team default/);
    send("Hello");
    expect(
      await screen.findByText(
        /This agent profile can't be used now\. Choose another one\./,
      ),
    ).toBeInTheDocument();
    await waitFor(() =>
      expect(
        calls.filter((call) => call.url === "/api/v1/profiles"),
      ).toHaveLength(2),
    );
  });
});

// WEB-U-050 failed under load: "+" gains "Agent profile…" only once the profiles arrive, and they were asked for only
// after the session answered, two round trips on a fresh load (a person's too). Its choices are asked for at once now.
describe("WEB-U-196 New task asks for its choices without waiting for the session", () => {
  it("requests the profiles, models and environments while the session is still unanswered", async () => {
    const { calls } = start(undefined, () => new Promise<Response>(() => {}));
    await waitFor(() =>
      expect(calls.map((call) => call.url)).toEqual(
        expect.arrayContaining([
          "/api/v1/profiles",
          "/api/v1/models",
          "/api/v1/templates",
        ]),
      ),
    );
  });
});

// TEST: WEB-U-587
// WEB-U-587 (decided on 15 Dec 2026, WEB-U-273's rule): while New task's first message is on its way, its workspace and
// profile chips are unavailable but keep the keyboard's focus: aria-disabled, never natively disabled.
describe("WEB-U-587 New task's chips while the first message is sent", () => {
  it.each([
    ["Agent profile…", /^Agent:/, /Notes only/],
    ["Workspace…", /^Workspace:/, /Pipeline notes/],
  ] as const)(
    "the %s chip keeps the focus, aria-disabled",
    async (item, name, choice) => {
      // The task is still being made: the first message stays on its way.
      start(() => new Promise<Response>(() => {}), undefined, [
        workspace({ name: "Pipeline notes" }),
      ]);
      await addFromPlus(item);
      fireEvent.click(
        await screen.findByRole("menuitemradio", { name: choice }),
      );
      const chip = await screen.findByRole("button", { name });
      fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
        target: { value: "Summarise the notes" },
      });
      chip.focus();
      fireEvent.click(screen.getByRole("button", { name: "Send" }));
      await waitFor(() =>
        expect(chip).toHaveAttribute("aria-disabled", "true"),
      );
      expect(chip).toHaveFocus();
      expect(chip).toHaveProperty("disabled", false);
    },
  );
});

// TEST: WEB-U-589
// WEB-U-589 (decided on 15 Dec 2026, WEB-U-273's rule): New task's workspace or profile chip removed with its X while the
// X has the focus takes the X away; the other chip's X takes the focus, or the message box when no chip is left, never
// the page. A focus elsewhere stays, and on a touch screen the box isn't focused (its keyboard would open).
describe("WEB-U-589 removing a New task chip hands the focus on", () => {
  const removeWorkspace = { name: /^Remove workspace Pipeline notes/ };
  const removeProfile = { name: /^Remove agent profile Notes only/ };
  async function chips(both: boolean) {
    start(undefined, undefined, [workspace({ name: "Pipeline notes" })]);
    await addFromPlus("Workspace…");
    fireEvent.click(
      await screen.findByRole("menuitemradio", { name: /Pipeline notes/ }),
    );
    if (both) await choose(/Notes only/);
    return screen.findByRole("button", removeWorkspace);
  }
  const box = () => screen.getByRole("textbox", { name: "Message" });

  it("gives the other chip's X the focus", async () => {
    const x = await chips(true);
    x.focus();
    fireEvent.click(x);
    await waitFor(() =>
      expect(screen.queryByRole("button", removeWorkspace)).toBeNull(),
    );
    expect(screen.getByRole("button", removeProfile)).toHaveFocus();
    // And the last one, to the box.
    fireEvent.click(screen.getByRole("button", removeProfile));
    await waitFor(() => expect(box()).toHaveFocus());
  });

  it("gives the box the focus when no chip is left", async () => {
    const x = await chips(false);
    x.focus();
    fireEvent.click(x);
    await waitFor(() => expect(box()).toHaveFocus());
  });

  it("leaves a focus that is elsewhere", async () => {
    const x = await chips(false);
    const add = screen.getByRole("button", { name: "Add" });
    add.focus();
    fireEvent.click(x);
    await waitFor(() =>
      expect(screen.queryByRole("button", removeWorkspace)).toBeNull(),
    );
    expect(add).toHaveFocus();
  });

  it("doesn't focus the box on a touch screen", async () => {
    vi.stubGlobal(
      "matchMedia",
      (query: string) =>
        ({
          matches: query === "(pointer: coarse)",
          media: query,
          addEventListener: () => undefined,
          removeEventListener: () => undefined,
        }) as unknown as MediaQueryList,
    );
    const x = await chips(false);
    x.focus();
    fireEvent.click(x);
    await waitFor(() =>
      expect(screen.queryByRole("button", removeWorkspace)).toBeNull(),
    );
    expect(box()).not.toHaveFocus();
  });
});

// TEST: WEB-U-591
// WEB-U-591 (decided on 15 Dec 2026, WEB-U-273's rule): New task's first message failed; its Retry pressed from the
// keyboard goes once the retry starts, and the message box takes the focus, in its kept form while the message is sent,
// not the page. A focus elsewhere stays, and on a touch screen the box isn't focused.
describe("WEB-U-591 New task's Retry that goes hands the focus to the box", () => {
  async function retried(focus?: () => HTMLElement, succeeds = false) {
    let tries = 0;
    const page = start(() => {
      tries++;
      // The first try fails; the retry stays on its way, or is made.
      return tries === 1
        ? problem(500, "internal")
        : succeeds
          ? Response.json(created, { status: 201 })
          : new Promise<Response>(() => {});
    });
    fireEvent.change(await screen.findByRole("textbox", { name: "Message" }), {
      target: { value: "Summarise the notes" },
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Send" })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const retry = await screen.findByRole("button", { name: "Retry message" });
    const focused = focus?.() ?? retry;
    focused.focus();
    fireEvent.click(retry);
    await waitFor(() =>
      expect(
        screen.queryByRole("button", { name: "Retry message" }),
      ).toBeNull(),
    );
    return Object.assign(focused, { page });
  }
  const box = () => screen.getByRole("textbox", { name: "Message" });

  it("gives the box the focus while the retry is sent", async () => {
    await retried();
    await waitFor(() => expect(box()).toHaveFocus());
    expect(box()).not.toBeDisabled();
  });

  it("carries the focus on to the task page when the retry is made", async () => {
    const { page } = await retried(undefined, true);
    await waitFor(() => expect(push).toHaveBeenCalled());
    expect(page.cache.getQueryData(carriedFocusKey(created.id))).toEqual(
      expect.any(Number),
    );
  });

  it("carries nothing when the box took the focus only after the Retry was pressed elsewhere", async () => {
    let made: (response: Response) => void = () => {};
    let tries = 0;
    const page = start(() => {
      tries++;
      return tries === 1
        ? problem(500, "internal")
        : new Promise<Response>((resolve) => {
            made = resolve;
          });
    });
    fireEvent.change(await screen.findByRole("textbox", { name: "Message" }), {
      target: { value: "Summarise the notes" },
    });
    await waitFor(() =>
      expect(screen.getByRole("button", { name: "Send" })).toBeEnabled(),
    );
    fireEvent.click(screen.getByRole("button", { name: "Send" }));
    const retry = await screen.findByRole("button", { name: "Retry message" });
    screen.getByRole("button", { name: "Add" }).focus();
    fireEvent.click(retry);
    await waitFor(() => expect(tries).toBe(2));
    // The person goes to the box while the retry is on its way.
    screen.getByRole("textbox", { name: "Message" }).focus();
    made(Response.json(created, { status: 201 }));
    await waitFor(() => expect(push).toHaveBeenCalled());
    expect(
      page.cache.getQueryData(carriedFocusKey(created.id)),
    ).toBeUndefined();
  });

  it("carries nothing when the focus was elsewhere", async () => {
    const { page } = await retried(
      () => screen.getByRole("button", { name: "Add" }),
      true,
    );
    await waitFor(() => expect(push).toHaveBeenCalled());
    expect(
      page.cache.getQueryData(carriedFocusKey(created.id)),
    ).toBeUndefined();
  });

  it("leaves a focus that is elsewhere", async () => {
    const add = await retried(() =>
      screen.getByRole("button", { name: "Add" }),
    );
    expect(add).toHaveFocus();
    expect(box()).not.toHaveFocus();
  });

  it("doesn't focus the box on a touch screen", async () => {
    vi.stubGlobal(
      "matchMedia",
      (query: string) =>
        ({
          matches: query === "(pointer: coarse)",
          media: query,
          addEventListener: () => undefined,
          removeEventListener: () => undefined,
        }) as unknown as MediaQueryList,
    );
    await retried();
    expect(box()).not.toHaveFocus();
  });
});
