import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

type Turn = { text: string; reads?: string[]; refused?: boolean };

/** A task that already has these turns, open on `page`. */
async function open(page: Page, turns: Turn[], filesChanged?: number) {
  await signIn(page);
  const url = await createConversation(page);
  const fixture = (name: string, data: object) =>
    page.request.post(`/api/v1/conversations${url.slice(2)}/_fixture/${name}`, {
      data,
    });
  expect((await fixture("turns", { turns })).status()).toBe(204);
  if (filesChanged !== undefined)
    await fixture("files-changed", { count: filesChanged });
  await page.goto(url);
  await expect(page.getByText(turns[0]!.text, { exact: true })).toBeVisible();
  return url;
}
const box = (page: Page) => page.getByLabel("Message", { exact: true });
const fold = (page: Page) => page.getByRole("region", { name: "Left out" });
const dialog = (page: Page) => page.getByRole("dialog");
const back = (page: Page, text: string) =>
  page.getByRole("button", {
    name: `Go back to before this message: ${text}`,
  });
const on = (page: Page, text: string) =>
  page.getByRole("button", { name: `Continue from here: ${text}` });
const refusedTwice: Turn[] = [
  { text: "Plan the fair" },
  { text: "Write the safety page", refused: true },
  { text: "Write the safety page again", refused: true },
];
/** Nothing of the page stands past the window's edges: only the conversation scrolls. */
const fits = (page: Page) =>
  page.evaluate(() => {
    const { scrollWidth, scrollHeight } = document.documentElement;
    return (
      scrollWidth <= window.innerWidth && scrollHeight <= window.innerHeight
    );
  });

const SIZES = [
  [1280, 800],
  [390, 844],
] as const;

for (const [width, height] of SIZES) {
  // WEB-E2E-230 (backs WEB-U-736, -738, -739; ADR-0048): a refusal from start to end, as it was reported: refused, tried
  // again, refused again; one press goes back before both, and the task goes on.
  test(`WEB-E2E-230 a refused task goes on from before the refusals ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await open(page, refusedTwice, 1);
    const status = page.getByLabel("Run status");
    await expect(status).toContainText("Failed");
    const listed = page.locator('.task-mark[data-status="failed"]');
    await expect(listed).toHaveCount(1);
    // The arrow stands in the middle of its line; both are measured at once, as the page may still scroll.
    const apart = await page
      .locator(".turn-footer:has(.icon-action)")
      .first()
      .evaluate((footer) => {
        const middle = (part: string) => {
          const at = footer.querySelector(part)!.getBoundingClientRect();
          return at.top + at.height / 2;
        };
        return Math.abs(middle(".icon-action") - middle(".turn-ended"));
      });
    expect(apart).toBeLessThanOrEqual(1);
    await back(page, "Write the safety page again").click();
    await expect(dialog(page)).toContainText(
      "The agent forgets the last 2 messages. You can bring them back.",
    );
    await expect(dialog(page)).toContainText("1 file changed since then.");
    await capture(page, `go-back-question-${width}`);
    await dialog(page).getByRole("button", { name: "Go back" }).click();
    await expect(dialog(page)).toHaveCount(0);
    await expect(fold(page)).toContainText("2 messages left out");
    await expect(status).not.toContainText("Failed");
    // Nor does the list of tasks, which the page reads again.
    await expect(listed).toHaveCount(0);
    await expect(box(page)).toHaveValue("Write the safety page again");
    await expect(box(page)).toBeFocused();
    expect(await fits(page)).toBe(true);
    await capture(page, `go-back-folded-${width}`);

    await box(page).fill("Write a short safety page");
    await box(page).press("Enter");
    await expect(
      page.getByText("Write a short safety page", { exact: true }),
    ).toBeVisible();
    await expect(status).toContainText("Done", { timeout: 20_000 });
    await expect(fold(page)).toContainText("2 messages left out");
  });

  // WEB-E2E-230: the very first message refused leaves an empty task with the text in the box.
  test(`WEB-E2E-230 the first message refused goes back to an empty task ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await open(page, [{ text: "Only this", refused: true }]);
    await back(page, "Only this").click();
    await dialog(page).getByRole("button", { name: "Go back" }).click();
    await expect(fold(page)).toContainText("1 message left out");
    await expect(box(page)).toHaveValue("Only this");
    await expect(page.getByLabel("Run status")).not.toContainText("Failed");
  });
}

// WEB-E2E-232 (backs WEB-U-737, -740; ADR-0048): left out, reloaded, seen in a second tab, brought back there after two
// new messages: the part stands in its old place, then the new ones.
test("WEB-E2E-232 a part comes back in its old place, in both tabs", async ({
  page,
}) => {
  const url = await open(page, [
    { text: "First" },
    { text: "Second" },
    { text: "Third" },
  ]);
  const other = await page.context().newPage();
  await other.goto(url);
  await expect(other.getByText("Third", { exact: true })).toBeVisible();
  await on(page, "First").click();
  await dialog(page)
    .getByRole("button", { name: "Continue from here" })
    .click();
  // The second tab hears of it, and a reload shows the same.
  await expect(fold(other)).toContainText("2 messages left out");
  await page.reload();
  await expect(fold(page)).toContainText("2 messages left out");

  for (const text of ["Fourth", "Fifth"]) {
    await box(page).fill(text);
    await box(page).press("Enter");
    await expect(page.getByText(text, { exact: true })).toBeVisible();
    await expect(page.getByLabel("Run status")).toContainText("Done", {
      timeout: 20_000,
    });
  }
  await expect(other.getByText("Fifth", { exact: true })).toBeVisible();
  await expect(other.getByLabel("Run status")).toContainText("Done");
  // Opened, it can be read, and nothing in it acts.
  const open_ = fold(other).getByRole("button", { name: /messages left out/ });
  await open_.click();
  await expect(fold(other).getByText("Second", { exact: true })).toBeVisible();
  await expect(
    fold(other).getByRole("button", { name: /Continue from here|Go back/ }),
  ).toHaveCount(0);
  await capture(other, "left-out-opened");
  await fold(other).getByRole("button", { name: "Bring back" }).click();
  for (const tab of [other, page]) {
    await expect(fold(tab)).toHaveCount(0);
    expect(
      await tab.locator(".conversation-turn .user-message").allInnerTexts(),
    ).toEqual(["First", "Second", "Third", "Fourth", "Fifth"]);
  }
  await expect(other.locator(".conversation-turn").nth(1)).toBeFocused();
});

// WEB-E2E-233 (backs WEB-U-740, -755; ADR-0048): keyboard only, and a thumb at 390 and 320 px.
test("WEB-E2E-233 by keyboard only", async ({ page }) => {
  await open(page, [{ text: "First" }, { text: "Second" }]);
  const arrow = on(page, "First");
  await arrow.focus();
  await expect(page.locator(".action-tooltip")).toHaveText(
    "Continue from here",
  );
  await page.keyboard.press("Enter");
  await expect(dialog(page)).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(dialog(page)).toHaveCount(0);
  await expect(arrow).toBeFocused();
  await page.keyboard.press("Enter");
  await dialog(page)
    .getByRole("button", { name: "Continue from here" })
    .focus();
  await page.keyboard.press("Enter");
  await expect(box(page)).toBeFocused();
  const line = fold(page).getByRole("button", { name: /message left out/ });
  await line.focus();
  await page.keyboard.press("Space");
  await expect(line).toHaveAttribute("aria-expanded", "true");
  await page.keyboard.press("Tab");
  await expect(
    fold(page).getByRole("button", { name: "Bring back" }),
  ).toBeFocused();
});

for (const width of [390, 320])
  for (const language of ["en", "ta", "th"])
    test(`WEB-E2E-233 by thumb at ${width} px in ${language}`, async ({
      browser,
    }) => {
      const context = await browser.newContext({
        viewport: { width, height: 844 },
        hasTouch: true,
        isMobile: true,
      });
      try {
        const page = await context.newPage();
        await open(page, [
          { text: "First" },
          { text: "Second" },
          { text: "Third", refused: true },
        ]);
        await page.evaluate(
          (code) => localStorage.setItem("tensorquay-language", code),
          language,
        );
        await page.reload();
        await expect(page.locator("html")).toHaveAttribute("lang", language);
        // Always there, without a pointer over it, and big enough for a thumb.
        const arrow = page.locator(".turn-footer .icon-action button").first();
        await expect(arrow).toBeVisible();
        const size = await arrow.boundingBox();
        expect(size?.width).toBeGreaterThanOrEqual(44);
        expect(size?.height).toBeGreaterThanOrEqual(44);
        expect(await fits(page)).toBe(true);
        await arrow.tap();
        const asked = dialog(page);
        await expect(asked).toBeVisible();
        expect(await fits(page)).toBe(true);
        await capture(page, `go-back-${language}-${width}`);
        await asked.locator(".dialog-actions button").last().tap();
        const line = page.locator(".left-out");
        await expect(line).toBeVisible();
        const button = await line.locator("button").last().boundingBox();
        expect(button?.height).toBeGreaterThanOrEqual(44);
        expect((button?.x ?? 0) + (button?.width ?? 0)).toBeLessThanOrEqual(
          width,
        );
        expect(await fits(page)).toBe(true);
        await capture(page, `left-out-${language}-${width}`);
      } finally {
        await context.close();
      }
    });
