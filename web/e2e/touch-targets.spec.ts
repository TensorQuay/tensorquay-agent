import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-381 (UI-GUIDELINES §5, "Checked automatically"): on a touch screen every control of the task page that a finger
// presses is at least 44 px high and wide. Menu, Files, the header's "…", the model, Add and Send were 36 px (seen on
// 25 Dec 2026, on a phone).
const TOUCH = 44;

/** The page's visible buttons and links that are smaller than a finger needs, by name and size. */
async function tooSmall(page: Page) {
  return page.evaluate((least) => {
    const small: string[] = [];
    for (const element of document.querySelectorAll<HTMLElement>(
      "header button, header a, .conversation-bar button, .conversation-bar a, .composer button, .composer-card button",
    )) {
      const { left, top, width, height } = element.getBoundingClientRect();
      if (!element.checkVisibility() || width === 0) continue;
      // What counts is where a finger still reaches it: a small disc may have a larger ground (the composer's two).
      const reach = least / 2 - 1;
      const [x, y] = [left + width / 2, top + height / 2];
      const reached = [
        [x - reach, y],
        [x + reach, y],
        [x, y - reach],
        [x, y + reach],
      ].every(([atX, atY]) =>
        element.contains(document.elementFromPoint(atX ?? 0, atY ?? 0)),
      );
      if (reached) continue;
      const name =
        element.getAttribute("aria-label") ?? element.textContent?.trim() ?? "";
      // Half a pixel less is the browser's rounding.
      if (height < least - 0.5 || width < least - 0.5)
        small.push(`${name}: ${Math.round(width)} × ${Math.round(height)}`);
    }
    return small;
  }, TOUCH);
}

test.describe("on a phone", () => {
  test.use({
    hasTouch: true,
    isMobile: true,
    viewport: { width: 390, height: 844 },
  });

  test("WEB-E2E-381 a task's controls are 44 px for a finger", async ({
    page,
  }) => {
    await signIn(page);
    const task = await createConversation(page);
    await page.goto(task);
    await expect(
      page.getByRole("textbox", { name: "Message", exact: true }),
    ).toBeVisible();
    expect(await tooSmall(page)).toEqual([]);
    // Nothing got wider than the screen for it.
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    ).toBe(true);
  });
});

test("WEB-E2E-381 with a mouse the controls keep their size", async ({
  page,
}) => {
  await signIn(page);
  const task = await createConversation(page);
  await page.goto(task);
  const send = page.getByRole("button", { name: "Send", exact: true });
  await expect(send).toBeVisible();
  expect((await send.boundingBox())?.height).toBeLessThan(TOUCH - 4);
});
