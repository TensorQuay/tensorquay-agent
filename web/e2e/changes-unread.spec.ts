import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-282 (backs WEB-U-824 and WEB-U-825): a run whose changes can't be read. Found on 27 December 2026 on a task with
// very many files: the line under the answer said "No files changed".
for (const { language, line, again, width, height } of [
  {
    language: "en-US",
    line: "What changed couldn't be read",
    again: "Try again",
    width: 1280,
    height: 800,
  },
  {
    language: "en-US",
    line: "What changed couldn't be read",
    again: "Try again",
    width: 390,
    height: 844,
  },
  {
    language: "ta",
    line: "என்ன மாறியது என்பதைப் படிக்க முடியவில்லை",
    again: "மீண்டும் முயல்",
    width: 320,
    height: 700,
  },
] as const)
  test.describe(`${language} ${String(width)}`, () => {
    test.use({ locale: language, viewport: { width, height } });
    test("WEB-E2E-282 changes that can't be read say so, with Try again", async ({
      page,
    }) => {
      await page.addInitScript(
        (code) => {
          localStorage.setItem("tensorquay-language", code);
        },
        language === "ta" ? "ta" : "en",
      );
      let broken = true;
      await page.route(/\/runs\/[^/]+\/changes(\?|$)/, (route) =>
        broken
          ? route.fulfill({
              status: 502,
              json: {
                error: {
                  code: "upstream_invalid",
                  message: "The runtime sent an invalid reply.",
                  retryable: true,
                },
              },
            })
          : route.continue(),
      );
      await signIn(page);
      await page.goto(await createConversation(page));
      const input = page.locator("textarea").first();
      await input.fill("Review the workspace");
      await input.press("Enter");
      const footer = page.locator(".turn-footer");
      await expect(footer.getByText(line)).toBeVisible({ timeout: 30_000 });
      const button = footer.getByRole("button", { name: again });
      await expect(button).toBeVisible();
      await expect(footer).not.toContainText(/\d+ files|No files/);
      // Nothing leaves the window sideways, and the line isn't cut.
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth - window.innerWidth,
        ),
      ).toBeLessThanOrEqual(0);
      const box = await button.boundingBox();
      expect((box?.x ?? 0) + (box?.width ?? 0)).toBeLessThanOrEqual(width);
      expect(await axeViolations(page)).toEqual([]);
      await capture(page, `changes-unread-${language}-${String(width)}`);
      // Pressed with the keyboard while they still can't be read: the button keeps its place and the focus.
      await button.focus();
      await page.keyboard.press("Enter");
      await expect(button).toBeFocused();
      await expect(footer.getByText(line)).toBeVisible();
      await expect(button).not.toHaveAttribute("aria-busy", "true");
      broken = false;
      // The page may be first with its own next try: the key then does nothing.
      await page.keyboard.press("Enter");
      await expect(footer.getByText(line)).toHaveCount(0);
      await expect(button).toHaveCount(0);
    });
  });
