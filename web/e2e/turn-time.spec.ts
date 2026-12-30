import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Locator, type Page } from "./test";

// WEB-E2E-200 (design note message-times): when each message came and when each answer ended, in the reader's own time
// zone, beside the turn and never in its way.
test.use({ timezoneId: "Asia/Singapore", locale: "en-GB" });

const box = async (locator: Locator) => {
  const found = await locator.boundingBox();
  if (!found) throw new Error("not on the page");
  return found;
};

/** The three turns, read on 18 December 2026 at noon in Singapore, the page in `language`. */
async function open(page: Page, language: string) {
  await page.clock.setFixedTime(new Date("2026-12-18T12:00:00+08:00"));
  // Each run's changes were recorded: a turn whose changes never were says nothing of files (WEB-U-824), and the line
  // beside the time is what is looked at here.
  await page.route(/\/runs\/[^/]+\/changes(\?|$)/, (route) =>
    route.fulfill({
      json: {
        run_id: new URL(route.request().url()).pathname.split("/").at(-2),
        live: false,
        running: false,
        truncated: false,
        files: [],
      },
    }),
  );
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("Show the times of three turns");
  await input.press("Enter");
  await expect(page.getByText("the totals now net them out")).toBeVisible();
  // Read again, in the language: replay shows what the stream did.
  await page.evaluate(
    (code) => localStorage.setItem("tensorquay-language", code),
    language,
  );
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("lang", language);
  await expect(page.getByText("the totals now net them out")).toBeVisible();
}

for (const [width, height, language, scheme] of [
  [1440, 900, "en", "light"],
  [1440, 900, "en", "dark"],
  [1440, 900, "ta", "light"],
  [390, 844, "en", "light"],
  [390, 844, "ja", "light"],
  [390, 844, "ta", "dark"],
  [320, 700, "en", "light"],
  [320, 700, "ta", "light"],
] as const)
  test(`WEB-E2E-200 each message and answer shows its time ${width} ${language} ${scheme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ colorScheme: scheme });
    await open(page, language);
    const turns = page.locator(".conversation-turn");
    await expect(turns).toHaveCount(3);
    const times = page.locator('.transcript-items time > [aria-hidden="true"]');
    await expect(times).toHaveCount(6);
    if (language === "en")
      await expect(times).toHaveText([
        "16 Dec, 18:20",
        "16 Dec, 18:21",
        "17 Dec, 22:10",
        "17 Dec, 22:14",
        "10:42",
        "10:47",
      ]);
    if (language === "en") {
      await expect(page.locator(".turn-ended").first()).toHaveText(
        /^Stopped 16 Dec, 18:21/,
      );
      await expect(page.locator(".turn-ended").last()).toHaveText(
        /^Answered 10:47/,
      );
    }
    for (const turn of await turns.all()) {
      const message = await box(turn.locator(".user-message"));
      const sent = await box(turn.locator(".message-time"));
      // Under the bubble, on its side, on one line.
      expect(sent.y).toBeGreaterThanOrEqual(message.y + message.height - 1);
      expect(sent.y - message.y - message.height).toBeLessThanOrEqual(12);
      expect(
        Math.abs(sent.x + sent.width - message.x - message.width),
      ).toBeLessThanOrEqual(1);
      expect(sent.height).toBeLessThanOrEqual(26);
      expect(message.x + message.width).toBeLessThanOrEqual(width);
    }
    const last = turns.last();
    const ended = await box(last.locator(".turn-ended"));
    const summary = await box(last.locator(".turn-summary"));
    const dot = await last
      .locator(".turn-summary")
      .evaluate((element) => getComputedStyle(element, "::before").content);
    expect(ended.x + ended.width).toBeLessThanOrEqual(width);
    expect(ended.height).toBeLessThanOrEqual(26);
    if (width === 1440) {
      // It leads the summary on one line, with the dot between them.
      expect(Math.abs(ended.y - summary.y)).toBeLessThanOrEqual(3);
      expect(summary.x).toBeGreaterThan(ended.x + ended.width - 1);
      expect(dot).toContain("·");
    } else {
      // A line of its own above the summary, with no dot.
      expect(summary.y).toBeGreaterThanOrEqual(ended.y + ended.height - 1);
      expect(dot).toBe("none");
    }
    // Nothing runs off the page.
    expect(
      await page.evaluate(
        () =>
          document.documentElement.scrollWidth -
          document.documentElement.clientWidth,
      ),
    ).toBeLessThanOrEqual(0);
    await capture(page, `turn-time-${width}-${language}-${scheme}`);
  });

for (const width of [1440, 320] as const)
  test(`WEB-E2E-200 the whole moment on hover and on the keyboard's focus ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await open(page, "en");
    for (const selector of [".message-time", ".turn-ended"]) {
      const place = page.locator(selector).last();
      const time = place.locator("time");
      const hint = place.locator(".hint");
      await expect(hint).toBeHidden();
      await expect(time.locator(".sr-only")).toHaveText(
        /^Friday,? 18 December 2026 at 10:4[27] GMT\+8$/,
      );
      await time.hover();
      await expect(hint).toBeVisible();
      const drawn = await box(hint);
      expect(drawn.x).toBeGreaterThanOrEqual(0);
      expect(drawn.x + drawn.width).toBeLessThanOrEqual(width);
      // Whole, not cut by the transcript's edge or the message box.
      const seen = await box(page.locator(".transcript-scroll"));
      expect(drawn.y).toBeGreaterThanOrEqual(seen.y);
      expect(drawn.y + drawn.height).toBeLessThanOrEqual(seen.y + seen.height);
      const covered = await hint.evaluate((element) => {
        const { left, right, top, bottom } = element.getBoundingClientRect();
        // The hint lets the pointer through, so what is drawn there is asked with it caught.
        (element as HTMLElement).style.pointerEvents = "auto";
        const hit = [
          [left + 3, top + 3],
          [right - 3, bottom - 3],
        ].map(([x = 0, y = 0]) => document.elementFromPoint(x, y) === element);
        (element as HTMLElement).style.pointerEvents = "";
        return hit.includes(false);
      });
      expect(covered, "the whole moment is on top").toBe(false);
      await capture(page, `turn-time-hint-${width}${selector}`);
      await page.mouse.move(0, 0);
      await expect(hint).toBeHidden();
      await time.focus();
      await expect(hint).toBeVisible();
      await time.blur();
      await expect(hint).toBeHidden();
    }
  });
