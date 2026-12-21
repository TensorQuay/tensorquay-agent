import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import { SLOW_RUN } from "./front/slow-run.mjs";
import { createConversation, signIn } from "./session";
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
    // Two runs: the muted choice's, and the one the reset line goes with.
    test.setTimeout(120_000);
    await resetFront(request, ["thinking-levels"]);
    await page.setViewportSize({ width, height: 860 });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await page.goto("/");

    // New task: the model's levels in the administrator's order, the default marked.
    await expect(thinking(page)).toHaveAccessibleName("Thinking: Medium");
    // By name, its icon goes before the level.
    if (width >= 768) {
      await expect(thinking(page).locator(".picker-icon")).toBeVisible();
      await expect(thinking(page).locator(".picker-name")).toBeVisible();
    }
    // Where New task's header is narrow the picker is its icon, as the model's and environment's are: the level is in
    // its tooltip and atop its menu (WEB-U-106).
    if (width < 768) {
      await expect(thinking(page).locator(".picker-icon")).toBeVisible();
      await expect(thinking(page).locator(".picker-name")).toBeHidden();
      await thinking(page).hover();
      await expect(
        header(page).locator(".picker-name-tip", {
          hasText: "Thinking: Medium",
        }),
      ).toBeVisible();
      await capture(page, `thinking-narrow-tip-${width}`);
      await thinking(page).click();
      await expect(
        page
          .getByRole("region", { name: "Thinking choices" })
          .locator(".picker-title"),
      ).toHaveText("Thinking: Medium");
      await page.keyboard.press("Escape");
    }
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

    // A task's own header names its choices, on a phone on a quiet line under the title (WEB-U-154): Thinking too, its
    // icon before the level, so a lone "Medium" says what it is (found in review on 21 Dec 2026).
    const model = header(page).getByRole("button", { name: /^Model: / });
    await expect(thinking(page).locator(".picker-name")).toBeVisible({
      visible: await model.locator(".picker-name").isVisible(),
    });
    await expect(thinking(page).locator(".picker-icon")).toBeVisible();
    await expect(thinking(page)).not.toHaveAttribute("aria-disabled", "true", {
      timeout: 60_000,
    });
    await capture(page, `thinking-header-${width}`);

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
    // It closes with its button (found in review on 21 Dec 2026: it sat over the person's message and never went).
    await page.getByRole("button", { name: "Close" }).click();
    await expect(line).toHaveCount(0);
    // And it goes once the next message is sent.
    await header(page)
      .getByRole("button", { name: /^Model: / })
      .click();
    await page.getByRole("menuitemradio", { name: /^GPT/ }).click();
    await thinking(page).click();
    await page.getByRole("menuitemradio", { name: "High" }).click();
    await expect(thinking(page)).toHaveAccessibleName("Thinking: High");
    await header(page)
      .getByRole("button", { name: /^Model: / })
      .click();
    await page.getByRole("menuitemradio", { name: /^Small/ }).click();
    await expect(line).toBeVisible();
    const input = page.getByLabel("Message", { exact: true });
    await input.fill("List the files");
    await input.press("Enter");
    await expect(line).toHaveCount(0);
    await expect(thinking(page)).not.toHaveAttribute("aria-disabled", "true", {
      timeout: 60_000,
    });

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

// WEB-E2E-222 (ADR-0047, WEB-U-705): a third choice in the header. Where the names no longer all fit, Thinking becomes
// its icon first, keeping its name for a screen reader and in its tooltip, and the model and the environment keep
// theirs; only when that isn't enough are all three icons.
async function openTask(page: Page, width: number) {
  await page.setViewportSize({ width, height: 860 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await signIn(page);
  await page.goto(await createConversation(page));
  const files = header(page).getByRole("button", { name: "Files" });
  if ((await files.getAttribute("aria-expanded")) !== "true")
    await files.click();
  await expect(files).toHaveAttribute("aria-expanded", "true");
}
const named = (page: Page, name: RegExp) =>
  header(page).getByRole("button", { name });

test("WEB-E2E-222 beside the Files panel at 1280, Thinking is its icon and the others keep their names", async ({
  page,
}) => {
  await openTask(page, 1280);
  await expect(thinking(page).locator(".picker-icon")).toBeVisible();
  await expect(thinking(page).locator(".picker-name")).toBeHidden();
  await expect(thinking(page)).toHaveAccessibleName(/^Thinking: \S/);
  const level = (await thinking(page).getAttribute("aria-label")) ?? "";
  await thinking(page).hover();
  await expect(
    header(page).locator(".picker-name-tip", { hasText: level }),
  ).toBeVisible();
  for (const name of [/^Model: /, /^Environment: /]) {
    await expect(named(page, name).locator(".picker-name")).toBeVisible();
    await expect(named(page, name).locator(".picker-icon")).toBeHidden();
  }
  await capture(page, "thinking-compact-first-1280");
});

test("WEB-E2E-222 at the narrowest width that keeps the choices on the title's line, all three are icons", async ({
  page,
}) => {
  // 560: the header is 528 px wide; under 520 its choices take their own line, by name (WEB-U-154).
  await page.setViewportSize({ width: 560, height: 860 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await signIn(page);
  await page.goto(await createConversation(page));
  for (const name of [/^Model: /, /^Thinking: \S/, /^Environment: /]) {
    await expect(named(page, name).locator(".picker-icon")).toBeVisible();
    await expect(named(page, name).locator(".picker-name")).toBeHidden();
  }
  await capture(page, "thinking-compact-all-560");
});

// WEB-E2E-224 (WEB-U-705; found in review on 21 Dec 2026): a task's automatic title arrives after its first run. The
// header measures again, so Thinking gives way rather than the long title. At 1280 with Files closed: beside Files,
// Thinking is an icon already with a short title (WEB-E2E-222).
test("WEB-E2E-224 a long title arriving after the first run makes Thinking give way, not the title", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 860 });
  await page.emulateMedia({ reducedMotion: "reduce" });
  await signIn(page);
  await page.goto(await createConversation(page));
  await expect(thinking(page).locator(".picker-name")).toBeVisible();
  const title =
    "Quarterly sales by region with the returns and the regional notes";
  const input = page.getByLabel("Message", { exact: true });
  await input.fill(`Title the task ${title}`);
  await input.press("Enter");
  const heading = header(page).getByRole("heading", { level: 1 });
  await expect(heading).toHaveText(title);
  await expect(thinking(page).locator(".picker-icon")).toBeVisible();
  await expect(thinking(page).locator(".picker-name")).toBeHidden();
  for (const name of [/^Model: /, /^Environment: /])
    await expect(named(page, name).locator(".picker-name")).toBeVisible();
  expect(
    await heading.evaluate(
      (element) => element.scrollWidth > element.clientWidth,
    ),
  ).toBe(false);
  await capture(page, "thinking-title-arrives-1280");
});
