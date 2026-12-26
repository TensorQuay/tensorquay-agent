import { fireEvent, screen, within } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { ApiError } from "../api/error";
import { showModels } from "../test/models-app";
import { fakeRoutes, route, UNUSED } from "../test/routes";

import type { RouteUses } from "./admin/routes";

/** Replaced by the harness once it renders (showModels). */
const router = vi.hoisted(() => ({ push: vi.fn<(href: string) => void>() }));
vi.mock("next/navigation", () => ({ useRouter: () => router }));
vi.mock("next/link", async () => {
  const { createElement } = await import("react");
  return {
    default: ({ href, children, ...rest }: Record<string, unknown>) =>
      createElement("a", { href, ...rest }, children as never),
  };
});

/** The delete dialog of a model that is used so. */
async function ask(uses: RouteUses | ApiError) {
  const fake = fakeRoutes({
    routes: [route("qwen", { display_name: "Qwen local" })],
    uses: { qwen: uses },
  });
  showModels(fake.api, router);
  fireEvent.click(
    await screen.findByRole("button", {
      name: "More actions for route Qwen local",
    }),
  );
  fireEvent.click(
    screen.getByRole("menuitem", { name: "Delete route Qwen local" }),
  );
  const dialog = screen.getByRole("dialog", {
    name: "Delete route Qwen local?",
  });
  return { dialog: within(dialog), fake };
}
const remove = { name: "Delete route" };

// WEB-U-784 (GW-I-617): before a model is deleted, the page says who uses it. It warns, and never stands in the way.
describe("WEB-U-784 who uses a model that is to be deleted", () => {
  it("says it all: tasks, watching ones, agent profiles and new helpers", async () => {
    const { dialog } = await ask({
      conversations: 12,
      recent_conversations: 3,
      watching: 2,
      profiles: ["Night watch", "Reviewer"],
      personal_profiles: 1,
      helpers: true,
    });
    expect(
      await dialog.findByText(
        "12 tasks use it, 3 in the last 7 days. A task can't answer until someone chooses another model for it.",
      ),
    ).toBeVisible();
    for (const line of [
      "2 tasks are watching: their watchers go on, but they can't answer them.",
      "Agent profiles that use it: Night watch and Reviewer.",
      "1 personal agent profile uses it.",
      "New helpers use it.",
    ])
      expect(dialog.getByText(line)).toBeVisible();
    expect(dialog.queryByText(/No task or agent profile/)).toBeNull();
  });

  it("says only what applies, and one of each as one", async () => {
    const { dialog } = await ask({
      ...UNUSED,
      conversations: 1,
      watching: 1,
    });
    expect(
      await dialog.findByText(/^1 task uses it, 0 in the last 7 days\./),
    ).toBeVisible();
    expect(
      dialog.getByText(
        "1 task is watching: its watchers go on, but it can't answer them.",
      ),
    ).toBeVisible();
    expect(dialog.queryByText(/profile/)).toBeNull();
    expect(dialog.queryByText(/helpers/)).toBeNull();
  });

  it("says so when nothing uses it", async () => {
    const { dialog } = await ask(UNUSED);
    expect(
      await dialog.findByText("No task or agent profile uses it."),
    ).toBeVisible();
  });

  it("still deletes when who uses it can't be read", async () => {
    const { dialog, fake } = await ask(
      new ApiError(503, "store_unavailable", "x"),
    );
    expect(
      await dialog.findByText(
        "Who uses it couldn't be read. Its tasks can't answer until someone chooses another model for them.",
      ),
    ).toBeVisible();
    fireEvent.click(dialog.getByRole("button", remove));
    expect(await screen.findByText("Deleted route Qwen local.")).toBeVisible();
    expect(fake.writes).toHaveLength(1);
  });
});
