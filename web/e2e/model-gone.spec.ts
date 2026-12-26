import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const GONE =
  "This task's model was deleted. Choose another model, then send your message again.";

// WEB-E2E-268 (WEB-U-783, WEB-U-784): an administrator reads who uses a model before deleting it; a task on it then says
// what happened, takes another model from its header, and the message, still in the box, goes.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-268 a deleted model, from the question to the next answer, ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    const task = await createConversation(page);

    // The question names who uses it; nothing is deleted here (the front's models are every test's).
    await page.goto("/settings/models");
    await page
      .getByRole("button", { name: "More actions for route DeepSeek Flash" })
      .click();
    await page
      .getByRole("menuitem", { name: "Delete route DeepSeek Flash" })
      .click();
    const dialog = page.getByRole("dialog", {
      name: "Delete route DeepSeek Flash?",
    });
    await expect(dialog).toContainText("2 tasks use it, 1 in the last 7 days.");
    await expect(dialog).toContainText("1 task is watching");
    await expect(dialog).toContainText("Agent profiles that use it: Reviewer.");
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `model-gone-question-${width}`);
    await dialog.getByRole("button", { name: "Cancel" }).click();

    // The task's model is gone until another one is chosen.
    let chosen = false;
    await page.route("**/api/v1/conversations/*/messages", (route) =>
      route.request().method() !== "POST" || chosen
        ? route.fallback()
        : route.fulfill({
            status: 409,
            json: {
              error: {
                code: "model_gone",
                message: "private diagnostic",
                retryable: false,
              },
            },
          }),
    );
    await page.route("**/api/v1/conversations/*", (route) => {
      if (route.request().method() === "PATCH") chosen = true;
      return route.fallback();
    });
    await page.goto(task);
    const box = page.getByRole("textbox", { name: "Message" });
    await box.fill("Anything new?");
    await page.getByRole("button", { name: "Send", exact: true }).click();
    await expect(
      page.getByRole("alert").filter({ hasText: GONE }),
    ).toBeVisible();
    await expect(box).toHaveValue("Anything new?");
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      ),
    ).toBeLessThanOrEqual(0);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `model-gone-task-${width}`);

    await page.getByRole("button", { name: /^Model: / }).click();
    await page.getByRole("menuitemradio", { checked: false }).first().click();
    await expect.poll(() => chosen).toBe(true);
    await page.getByRole("button", { name: "Send", exact: true }).click();
    await expect(
      page.getByRole("article", { name: "Your message" }).last(),
    ).toContainText("Anything new?");
    await expect(page.getByRole("alert").filter({ hasText: GONE })).toHaveCount(
      0,
    );
  });
