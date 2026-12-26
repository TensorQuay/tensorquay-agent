import type { Page } from "@playwright/test";

import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const WHY =
  "Not sent. This model's settings aren't valid, so no task can start with it.";

/** The model's settings are wrong until `fixed`: every message is refused as the gateway refuses it (GW-I-600). */
async function broken(page: Page) {
  const state = { fixed: false };
  await page.route("**/api/v1/conversations/*/messages", (route) =>
    route.request().method() !== "POST" || state.fixed
      ? route.fallback()
      : route.fulfill({
          status: 409,
          json: {
            error: {
              code: "model_settings_invalid",
              message: "private diagnostic",
              retryable: false,
              details: [
                { field: "local.reasoning", reason: "reasoning_invalid" },
              ],
            },
          },
        }),
  );
  return state;
}

// WEB-E2E-248 (WEB-U-759): a person whose task's model has wrong settings reads the cause as they send, on a task and on a
// new one; an administrator gets to that model with one press. The message isn't lost.
for (const role of ["member", "admin"] as const)
  for (const [width, height] of [
    [1280, 800],
    [390, 844],
  ] as const)
    test(`WEB-E2E-248 a model no task can start with, ${role} ${width}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height });
      await page.emulateMedia({ reducedMotion: "reduce" });
      await page.route("**/api/v1/auth/me", async (route) => {
        const answer = await route.fetch();
        const me = (await answer.json()) as Record<string, unknown>;
        await route.fulfill({ response: answer, json: { ...me, role } });
      });
      const model = await broken(page);
      await signIn(page);
      const task = await createConversation(page);
      for (const path of [task, "/"]) {
        await page.goto(path);
        const box = page.getByRole("textbox", { name: "Message" });
        await box.fill("Add the new chairs");
        await page.getByRole("button", { name: "Send", exact: true }).click();
        const why = page.getByRole("alert").filter({ hasText: WHY });
        const link = why.getByRole("link", { name: "Open Local model" });
        if (role === "admin") {
          await expect(why).toContainText(
            "Check its allowed reasoning levels.",
          );
          await expect(link).toHaveAttribute("href", "/settings/models/local");
          await expect(link).toHaveCSS("text-decoration-line", "underline");
        } else {
          await expect(why).toContainText(
            "Choose another model, or ask an administrator to check it.",
          );
          await expect(link).toHaveCount(0);
        }
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth - window.innerWidth,
          ),
        ).toBeLessThanOrEqual(0);
        expect(await axeViolations(page)).toEqual([]);
        await capture(
          page,
          `model-refused-${role}-${path === "/" ? "new" : "task"}-${width}`,
        );
      }

      // The new task that couldn't take its message isn't in the list, empty (WEB-U-802).
      await expect
        .poll(async () => {
          const answer = await page.request.get("/api/v1/conversations");
          const { items } = (await answer.json()) as {
            items: { title: string }[];
          };
          return items.filter((item) => item.title === "Add the new chairs");
        })
        .toEqual([]);

      // Put right: the same message goes with Retry.
      model.fixed = true;
      await page.getByRole("button", { name: "Retry" }).click();
      await expect(page).toHaveURL(/\/c\//);
      await expect(
        page.getByRole("article", { name: "Your message" }).last(),
      ).toContainText("Add the new chairs");
      await expect(
        page.getByRole("alert").filter({ hasText: WHY }),
      ).toHaveCount(0);
    });
