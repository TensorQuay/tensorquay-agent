import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

const row = (page: Page) =>
  page
    .getByRole("main")
    .getByRole("row")
    .filter({ hasText: "Workspace review" });

/** Opens the delete question for the workspace on a tab of its own. */
async function ask(page: Page) {
  await page.goto("/workspaces");
  await page
    .getByRole("main")
    .getByRole("button", { name: "More actions for Workspace review" })
    .click();
  await page.getByRole("menuitem", { name: "Delete", exact: true }).click();
  return page.getByRole("dialog", { name: "Delete workspace" });
}

// WEB-E2E-238 (backs WEB-U-742, 18.6.3): the same workspace is deleted in two tabs. The second press finds it gone,
// which is what was asked for: its question closes and the row goes, with no error.
test("WEB-E2E-238 a workspace deleted in another tab is taken as deleted", async ({
  page,
  context,
}) => {
  await signIn(page);
  await page.goto(await createConversation(page));
  const second = await context.newPage();
  const here = await ask(page);
  const there = await ask(second);
  await here.getByRole("button", { name: /^Delete/ }).click();
  await expect(row(page)).toHaveCount(0);
  const answer = second.waitForResponse(
    (response) => response.request().method() === "DELETE",
  );
  await there.getByRole("button", { name: /^Delete/ }).click();
  expect((await answer).status()).toBe(404);
  await second.waitForTimeout(1_000);
  await capture(second, "workspace-deleted-in-the-second-tab");
  await expect(there).toHaveCount(0);
  await expect(row(second)).toHaveCount(0);
  // The framework's own route announcer is an empty alert on every page.
  await expect(second.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(
    0,
  );
});

// WEB-E2E-241 (backs WEB-U-747, 18.6.3): the same with a task, deleted from the sidebar in two tabs.
test("WEB-E2E-241 a task deleted in another tab is taken as deleted", async ({
  page,
  context,
}) => {
  await signIn(page);
  await createConversation(page);
  const second = await context.newPage();
  const link = (tab: Page) =>
    tab.locator(".app-sidebar .conversation-link", {
      hasText: "Workspace review",
    });
  const question = async (tab: Page) => {
    await tab.goto("/");
    await link(tab).hover();
    await tab
      .locator(".app-sidebar")
      .getByRole("button", { name: /^More actions for Workspace review/ })
      .click();
    await tab.getByRole("menuitem", { name: /^Delete/ }).click();
    return tab.getByRole("dialog", { name: "Delete task" });
  };
  const here = await question(page);
  const there = await question(second);
  await here.getByRole("button", { name: "Delete task" }).click();
  await expect(link(page)).toHaveCount(0);
  const answer = second.waitForResponse(
    (response) => response.request().method() === "DELETE",
  );
  await there.getByRole("button", { name: "Delete task" }).click();
  expect((await answer).status()).toBe(404);
  await second.waitForTimeout(1_000);
  await capture(second, "task-deleted-in-the-second-tab");
  await expect(there).toHaveCount(0);
  await expect(link(second)).toHaveCount(0);
});
