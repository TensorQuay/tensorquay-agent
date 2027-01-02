import { capture } from "./evidence";
import { SILENT } from "./front/stays.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-406 (backs WEB-U-957; found on 1 Jan 2027): a model server that showed signs of life and wrote nothing held a
// task for eleven minutes, and the page only counted.
const open = async (page: Page, width: number, text: string) => {
  await page.setViewportSize({ width, height: 844 });
  await signIn(page);
  await page.goto(await createConversation(page));
  const input = page.getByLabel("Message", { exact: true });
  await input.fill(text);
  await input.press("Enter");
};
const fits = (page: Page) =>
  page.evaluate(
    () => document.documentElement.scrollWidth <= window.innerWidth,
  );

for (const width of [1280, 390]) {
  test(`WEB-E2E-406 two minutes without a word are said, and Stop is there ${width}`, async ({
    page,
  }) => {
    await page.clock.install();
    await open(page, width, SILENT);
    const group = page.getByRole("group", { name: "Activity" });
    await expect(group).toContainText("Thinking…");
    await page.clock.runFor(20_000);
    await expect(group).toContainText(
      "Waiting for the model to start answering…",
    );
    await page.clock.runFor(110_000);
    await expect(group).toContainText(
      /Nothing to show yet: the model may be thinking or writing\. You can wait, or stop · 2 min \d+ s/,
    );
    await expect(group).not.toContainText("Waiting for the model");
    await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();
    expect(await fits(page)).toBe(true);
    await capture(page, `silent-model-${width}`);
    // The time is read as one: at no width does a line end inside it.
    const time = group.locator(".run-elapsed").last();
    for (let wide = width - 30; wide <= width; wide += 3) {
      await page.setViewportSize({ width: wide, height: 844 });
      expect(
        await time.evaluate((said) => said.getClientRects().length),
        `${wide} px`,
      ).toBe(1);
    }
  });

  test(`WEB-E2E-406 a run that ended without a word says so ${width}`, async ({
    page,
  }) => {
    await open(page, width, "Fail with provider_error no_first_word");
    await expect(page.getByLabel("Run status")).toHaveText(
      "Failed: The model server answered but wrote nothing for a long time",
    );
    const outcome = page.locator(".turn-outcome");
    await expect(outcome).toContainText(
      "raise “First response within” in Settings › Administration › Models",
    );
    await expect(page.getByRole("button", { name: "Try again" })).toBeVisible();
    expect(await fits(page)).toBe(true);
    await capture(page, `silent-model-end-${width}`);
  });
}
