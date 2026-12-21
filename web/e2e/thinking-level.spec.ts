import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import { SLOW_RUN } from "./front/slow-run.mjs";
import { signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-220 (ADR-0047): a task's Thinking level in its header. Chosen on New task, shown in the task's header, muted
// while a run works, an icon on a narrow screen with the level in its tooltip and atop its menu, and one line when a
// model switch takes it back to the new model's default.
async function capture(page: Page, name: string) {
  if (!process.env.TQA_WEB_EVIDENCE_DIR) return;
  await mkdir(process.env.TQA_WEB_EVIDENCE_DIR, { recursive: true });
  await page.waitForFunction(() =>
    document
      .getAnimations()
      .every((animation) => animation.playState !== "running"),
  );
  await page.screenshot({
    path: join(process.env.TQA_WEB_EVIDENCE_DIR, `${name}.png`),
  });
}

const header = (page: Page) =>
  page.getByRole("region", { name: "Task header" });
const thinking = (page: Page) =>
  header(page).getByRole("button", { name: /^Thinking: / });

for (const width of [1280, 390])
  test(`WEB-E2E-220 a task's Thinking level at ${width}`, async ({
    page,
    request,
  }) => {
    await resetFront(request, ["thinking-levels"]);
    await page.setViewportSize({ width, height: 860 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await page.goto("/");

    // New task: the model's levels in the administrator's order, the default marked.
    await expect(thinking(page)).toHaveAccessibleName("Thinking: Medium");
    await thinking(page).click();
    const menu = page.getByRole("menu", { name: "Thinking" });
    await expect(menu.getByRole("menuitemradio")).toHaveText([
      "Low",
      "Medium (default)",
      "High",
    ]);
    await capture(page, `thinking-new-task-menu-${width}`);
    await menu.getByRole("menuitemradio", { name: "High" }).click();
    await expect(thinking(page)).toHaveAccessibleName("Thinking: High");

    // The task keeps it, and while its run works the choice is muted, saying why.
    const box = page.getByRole("textbox", { name: "Message" });
    await box.fill(SLOW_RUN);
    await box.press("Enter");
    await expect(page).toHaveURL(/\/c\//);
    await expect(thinking(page)).toHaveAccessibleName(/^Thinking: High/);
    await expect(thinking(page)).toHaveAttribute("aria-disabled", "true");
    await thinking(page).hover();
    await expect(page.getByRole("tooltip")).toHaveText(
      "Stop the current run before changing how much the agent thinks.",
    );
    await capture(page, `thinking-muted-${width}`);

    // Where the header is narrow the picker is its icon; the level is in its tooltip and atop its menu.
    if (width < 768) {
      await expect(thinking(page).locator(".picker-icon")).toBeVisible();
      await expect(thinking(page).locator(".picker-name")).toBeHidden();
    }
    await expect(thinking(page)).not.toHaveAttribute("aria-disabled", "true", {
      timeout: 60_000,
    });
    if (width < 768) {
      await page.mouse.move(0, 0);
      await thinking(page).hover();
      await expect(
        header(page).locator(".picker-name-tip", { hasText: "Thinking: High" }),
      ).toBeVisible();
      await capture(page, `thinking-narrow-tip-${width}`);
      await thinking(page).click();
      await expect(
        page
          .getByRole("region", { name: "Thinking choices" })
          .locator(".picker-title"),
      ).toHaveText("Thinking: High");
      await page.keyboard.press("Escape");
    } else {
      await capture(page, `thinking-header-${width}`);
    }

    // A model without High takes it back to its own default, and one line under the header says so.
    await header(page)
      .getByRole("button", { name: /^Model: / })
      .click();
    await page.getByRole("menuitemradio", { name: /^Small/ }).click();
    const line = page.getByText(
      "Thinking is back to Low, the default for Small.",
    );
    await expect(line).toBeVisible();
    await expect(thinking(page)).toHaveAccessibleName("Thinking: Low");
    await capture(page, `thinking-reset-line-${width}`);
    // The line is under the header, never over the transcript's own text.
    const headerBox = await header(page).boundingBox();
    const lineBox = await line.boundingBox();
    if (!headerBox || !lineBox) throw new Error("Both must be visible");
    expect(lineBox.y).toBeGreaterThanOrEqual(
      headerBox.y + headerBox.height - 1,
    );
    expect(lineBox.x + lineBox.width).toBeLessThanOrEqual(width);

    // Choosing again takes the line away; a model without levels has no Thinking choice.
    await thinking(page).click();
    await page.getByRole("menuitemradio", { name: "Minimal" }).click();
    await expect(line).toHaveCount(0);
    await header(page)
      .getByRole("button", { name: /^Model: / })
      .click();
    await page.getByRole("menuitemradio", { name: /^Plain/ }).click();
    await expect(thinking(page)).toHaveCount(0);
  });
