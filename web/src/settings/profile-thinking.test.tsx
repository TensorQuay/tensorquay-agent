import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import type { User } from "../protocol/generated/api";
import { choose, chosen } from "../test/picker";
import { showProfiles } from "../test/profile-app";
import { fakeProfiles, profile } from "../test/profiles";
import { LIMITS } from "../test/user";

import type { ChoicesApi } from "./ProfilesSettings";

/** Replaced by the harness once it renders (showProfiles). */
const router = vi.hoisted(() => ({ push: vi.fn<(href: string) => void>() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("next/link", async () => {
  const { createElement } = await import("react");
  return {
    default: ({ href, children, ...rest }: Record<string, unknown>) =>
      createElement("a", { href, ...rest }, children as never),
  };
});

const member: User = {
  id: "0195d8c0-0000-7000-8000-000000000002",
  email: "member@example.invalid",
  role: "member",
  internet: "none",
  limits: LIMITS,
  features: { agent_teams: false },
};
const model = (
  name: string,
  display: string,
  reasoning: { allowed: string[]; default: string } | null,
) => ({
  name,
  model: name,
  protocol: "openai_responses" as const,
  display_name: display,
  description: null,
  verified: null,
  context_window: 32768,
  vision: false,
  native_tools: true,
  runs_on: { where: "hosted" as const, provider: null },
  reasoning,
});
const choices: ChoicesApi = {
  models: () =>
    Promise.resolve({
      items: [
        model("gpt", "GPT", {
          allowed: ["low", "medium", "high"],
          default: "medium",
        }),
        model("small", "Small", {
          allowed: ["minimal", "low"],
          default: "low",
        }),
        model("plain", "Plain", null),
      ],
    }),
  templates: () =>
    Promise.resolve({
      items: [
        {
          name: "workstation",
          display_name: "Workstation",
          description: null,
          capabilities: ["shell"],
          is_default: true,
          cpus: 1,
          memory_mib: 512,
        },
      ],
    }),
  connectors: () => Promise.resolve({ items: [] }),
};
const ROUTES = ["gpt", "small", "plain"];
const page = () => {
  const form = screen
    .getByRole("group", { name: "Save or cancel" })
    .closest("form");
  if (!form) throw new Error("The page is a form");
  return form;
};
const thinking = () =>
  within(page()).queryByRole("button", { name: /^Thinking: / });
const save = () =>
  fireEvent.click(within(page()).getByRole("button", { name: "Save" }));
async function go(link: string) {
  fireEvent.click(await screen.findByRole("link", { name: link }));
  await screen.findByRole("group", { name: "Save or cancel" });
}
async function newProfile() {
  const fake = fakeProfiles({ profiles: [], routes: ROUTES });
  showProfiles(fake.api, choices, member, router);
  await go("Add agent profile");
  fireEvent.change(within(page()).getByLabelText("Display name"), {
    target: { value: "Reviewer" },
  });
  return fake;
}

describe("WEB-U-700 an agent profile's Thinking level", () => {
  it("is offered only for a model with levels, the default marked", async () => {
    await newProfile();
    // The task chooses its model: nothing to choose a level for.
    expect(thinking()).toBeNull();
    choose("Model", "Plain", page());
    expect(thinking()).toBeNull();
    choose("Model", "GPT", page());
    expect(chosen("Thinking", page())).toBe("Medium (default)");
    fireEvent.click(thinking() as HTMLElement);
    expect(
      screen.getAllByRole("menuitemradio").map((item) => item.textContent),
    ).toEqual(["Low", "Medium (default)", "High"]);
  });

  it("saves the level chosen, and none for the default", async () => {
    const fake = await newProfile();
    choose("Model", "GPT", page());
    choose("Thinking", "High", page());
    save();
    expect(
      await screen.findByText("Saved agent profile Reviewer."),
    ).toBeVisible();
    expect(fake.writes.at(-1)?.fields).toMatchObject({
      model_route: "gpt",
      reasoning_level: "high",
    });
  });

  it("sends no level for the model's default", async () => {
    const fake = await newProfile();
    choose("Model", "GPT", page());
    save();
    await screen.findByText("Saved agent profile Reviewer.");
    expect(fake.writes.at(-1)?.fields).toMatchObject({
      model_route: "gpt",
      reasoning_level: null,
    });
  });

  it("drops a level the newly chosen model doesn't offer", async () => {
    const fake = await newProfile();
    choose("Model", "GPT", page());
    choose("Thinking", "High", page());
    choose("Model", "Small", page());
    expect(chosen("Thinking", page())).toBe("Low (default)");
    save();
    await screen.findByText("Saved agent profile Reviewer.");
    expect(fake.writes.at(-1)?.fields).toMatchObject({
      model_route: "small",
      reasoning_level: null,
    });
  });

  it("shows a saved profile's level", async () => {
    const fake = fakeProfiles({
      profiles: [
        profile("review", {
          display_name: "Code review",
          model_route: "gpt",
          reasoning_level: "high",
        }),
      ],
      routes: ROUTES,
    });
    showProfiles(fake.api, choices, member, router);
    await go("Edit agent profile Code review");
    expect(chosen("Thinking", page())).toBe("High");
  });
});
