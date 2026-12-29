import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { profile } from "../test/profiles";
import { addFromPlus } from "../test/start-choices";
import { templates } from "../test/templates";
import { fakeGateway, me, task } from "../test/workspaces";

import { NewConversation } from "./NewConversation";

const push = vi.fn();
vi.mock("next/navigation", () => ({
  useRouter: () => ({ push }),
  usePathname: () => "/",
}));

const model = (
  name: string,
  display: string,
  reasoning: { allowed: string[]; default: string } | null,
) => ({
  name,
  model: name,
  protocol: "openai_responses",
  display_name: display,
  verified: null,
  context_window: 32768,
  vision: false,
  native_tools: true,
  runs_on: { where: "hosted", provider: null },
  description: null,
  reasoning,
});
// The first route is the one a new task starts on.
const models = {
  items: [
    model("gpt", "GPT", {
      allowed: ["low", "medium", "high"],
      default: "medium",
    }),
    model("small", "Small", { allowed: ["minimal", "low"], default: "low" }),
    model("wide", "Wide", { allowed: ["low", "high"], default: "low" }),
    model("plain", "Plain", null),
  ],
};
const reviewer = profile("reviewer", {
  display_name: "Reviewer",
  model_route: "gpt",
  reasoning_level: "low",
});
const created = task(
  "0195d8c0-0000-7000-8000-0000000000f1",
  "0195d8c0-0000-7000-8000-0000000000f1",
);

function start(
  made = () => Response.json(created, { status: 201 }),
  offered = () => [reviewer],
) {
  const gateway = fakeGateway({
    "GET /api/v1/auth/me": () => Response.json(me),
    "GET /api/v1/models": () => Response.json(models),
    "GET /api/v1/templates": () => Response.json(templates),
    "GET /api/v1/workspaces": () => Response.json({ items: [] }),
    "GET /api/v1/profiles": () => Response.json({ items: offered() }),
    "POST /api/v1/conversations": made,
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
  return gateway;
}
function send(text: string) {
  fireEvent.change(screen.getByRole("textbox", { name: "Message" }), {
    target: { value: text },
  });
  fireEvent.click(screen.getByRole("button", { name: "Send" }));
}
async function createdWith(calls: { url: string; body: unknown }[]) {
  await waitFor(() => expect(push).toHaveBeenCalled());
  return calls.filter((call) => call.url === "/api/v1/conversations").at(-1)
    ?.body as Record<string, unknown>;
}
async function level(from: string, to: string) {
  fireEvent.click(
    await screen.findByRole("button", { name: `Thinking: ${from}` }),
  );
  fireEvent.click(screen.getByRole("menuitemradio", { name: to }));
}
async function modelTo(from: string, to: string) {
  fireEvent.click(
    await screen.findByRole("button", { name: `Model: ${from}` }),
  );
  fireEvent.click(
    screen.getByRole("menuitemradio", { name: new RegExp(`^${to}`) }),
  );
}

afterEach(() => {
  vi.unstubAllGlobals();
  push.mockReset();
});

describe("WEB-U-703 a new task's Thinking level", () => {
  it("sends nothing when the default is kept", async () => {
    const { calls } = start();
    expect(
      await screen.findByRole("button", { name: "Thinking: Medium" }),
    ).toBeVisible();
    send("Hello");
    const body = await createdWith(calls);
    expect(body).toMatchObject({ model_route: "gpt" });
    expect(body).not.toHaveProperty("reasoning_level");
  });

  it("sends the level chosen", async () => {
    const { calls } = start();
    await level("Medium", "High");
    send("Hello");
    expect(await createdWith(calls)).toMatchObject({
      model_route: "gpt",
      reasoning_level: "high",
    });
  });

  it("sends nothing when the default is chosen again", async () => {
    const { calls } = start();
    await level("Medium", "High");
    await level("High", "Medium (default)");
    send("Hello");
    expect(await createdWith(calls)).not.toHaveProperty("reasoning_level");
  });

  it("keeps the level for a model that has it, and drops it for one that doesn't", async () => {
    const { calls } = start();
    await level("Medium", "High");
    await modelTo("GPT", "Wide");
    expect(
      await screen.findByRole("button", { name: "Thinking: High" }),
    ).toBeVisible();
    await modelTo("Wide", "Small");
    expect(
      await screen.findByRole("button", { name: "Thinking: Low" }),
    ).toBeVisible();
    send("Hello");
    const body = await createdWith(calls);
    expect(body).toMatchObject({ model_route: "small" });
    expect(body).not.toHaveProperty("reasoning_level");
  });

  it("isn't offered for a model without levels, and sends nothing", async () => {
    const { calls } = start();
    await level("Medium", "High");
    await modelTo("GPT", "Plain");
    await waitFor(() =>
      expect(screen.queryByRole("button", { name: /^Thinking/ })).toBeNull(),
    );
    send("Hello");
    expect(await createdWith(calls)).not.toHaveProperty("reasoning_level");
  });

  it("shows the agent profile's level, muted, and leaves it to the profile", async () => {
    const { calls } = start();
    await addFromPlus("Agent profile…");
    fireEvent.click(
      await screen.findByRole("menuitemradio", { name: /^Reviewer/ }),
    );
    const thinking = await screen.findByRole("button", {
      name: /^Thinking: Low/,
    });
    expect(thinking).toHaveAttribute("aria-disabled", "true");
    expect(thinking).toHaveAccessibleDescription(
      "Set by the agent profile Reviewer",
    );
    send("Hello");
    const body = await createdWith(calls);
    expect(body).toMatchObject({ profile: reviewer.id });
    expect(body).not.toHaveProperty("reasoning_level");
  });
});

// F310 (27 Dec 2026): the gateway answers a workspace that isn't shared any more with the same 403 as somebody else's
// task. No task was made, so nothing is said of one.
describe("WEB-U-845 a new task on a workspace that is no longer shared", () => {
  it("says that it is the workspace, and what to ask its owner for", async () => {
    start(() =>
      Response.json(
        {
          error: {
            code: "forbidden",
            message: "Private diagnostic",
            retryable: false,
          },
        },
        { status: 403 },
      ),
    );
    await screen.findByRole("button", { name: "Thinking: Medium" });
    send("Hello");
    expect(
      await screen.findByText(
        /You can no longer edit this workspace, so this task can't run here\. Ask the workspace's owner for Can edit\./,
      ),
    ).toBeVisible();
    expect(screen.queryByText(/belongs to somebody else/)).toBeNull();
  });
});

// WEB-U-865 (found on 28 Dec 2026 by WEB-E2E-374): an agent profile or an environment that was deleted while New task
// stood open is a code of its own for the gateway, and the page said that it didn't recognise the reason.
describe("WEB-U-865 a new task from something deleted meanwhile", () => {
  it.each([
    [
      "an agent profile",
      422,
      "unknown_reference",
      [{ field: "profile", reason: "unknown_reference" }],
      /This agent profile can't be used now\. Choose another one\./,
    ],
    [
      "an environment",
      422,
      "unknown_template",
      [],
      /This environment is no longer available\. Choose another environment\./,
    ],
    // No Desktop runs where it was asked for, and "a Desktop in a new task" is what was just refused (18.6.6).
    [
      "a Desktop where only microVMs run",
      409,
      "desktop_needs_docker",
      [],
      /A Desktop needs a Docker environment, and this installation starts none for this task\. Choose another environment\.$/,
    ],
  ] as const)(
    "names %s and says to choose another",
    async (_, status, code, details, words) => {
      start(() =>
        Response.json(
          {
            error: {
              code,
              message: "Private diagnostic",
              retryable: false,
              details,
            },
          },
          { status },
        ),
      );
      await screen.findByRole("button", { name: "Thinking: Medium" });
      send("Hello");
      expect(await screen.findByText(words)).toBeVisible();
      expect(screen.queryByText(/doesn't recognise/)).toBeNull();
    },
  );

  it.each([
    ["deleted", 422, "unknown_reference"],
    ["no longer usable", 409, "profile_unusable"],
  ] as const)(
    "never starts without the agent profile that is %s",
    async (_, status, code) => {
      let gone = false;
      const { calls } = start(
        () => {
          gone = true;
          return Response.json(
            {
              error: {
                code,
                message: "Private diagnostic",
                retryable: false,
                details: [{ field: "profile", reason: "unknown_reference" }],
              },
            },
            { status },
          );
        },
        () => (gone ? [] : [reviewer]),
      );
      await addFromPlus("Agent profile…");
      fireEvent.click(
        await screen.findByRole("menuitemradio", { name: /^Reviewer/ }),
      );
      send("Hello");
      // The list was read again: the profile is no longer in it, and still what the person chose.
      await screen.findByRole("button", { name: "Agent: Unavailable" });
      const asked = () =>
        calls.filter((call) => call.url === "/api/v1/conversations");
      fireEvent.click(screen.getByRole("button", { name: "Retry message" }));
      await waitFor(() => expect(asked()).toHaveLength(2));
      expect(asked()[1]?.body).toMatchObject({ profile: reviewer.id });
      expect(
        await screen.findByText(/This agent profile can't be used now\./),
      ).toBeVisible();
      expect(push).not.toHaveBeenCalled();
    },
  );
});
