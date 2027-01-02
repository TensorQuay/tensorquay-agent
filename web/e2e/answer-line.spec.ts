import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-383: what an answer shows has its own room, whatever the width of the transcript's column (the Files panel
// makes it narrow on a wide screen): the transcript's bar lies beside it, never over it, and no word of the line under
// an answer is broken.
const WIDTHS = [320, 390, 560, 700, 768, 860, 960, 1024, 1100, 1280, 1440];

/** What lies wrong at this width: words of the lines under the answers on two rows, and the bar over the text. */
const wrong = (page: Page) =>
  page.evaluate(() => {
    const found: string[] = [];
    for (const line of document.querySelectorAll(".turn-summary")) {
      const texts = document.createTreeWalker(line, NodeFilter.SHOW_TEXT);
      for (let text = texts.nextNode(); text; text = texts.nextNode())
        for (const word of (text.nodeValue ?? "").matchAll(/\S+/g)) {
          const range = document.createRange();
          range.setStart(text, word.index);
          range.setEnd(text, word.index + word[0].length);
          const rows = new Set(
            [...range.getClientRects()].map(({ top }) => Math.round(top)),
          );
          if (rows.size > 1) found.push(`"${word[0]}" is broken`);
        }
    }
    const items = document.querySelector(".transcript-items");
    const thumb = document.querySelector(".overlay-thumb");
    if (!items || !thumb) return ["no transcript or no bar"];
    const over =
      items.getBoundingClientRect().right - thumb.getBoundingClientRect().left;
    if (over > 0) found.push(`the bar lies ${over} px over the answer`);
    return found;
  });

/** Two frames on: the page has placed its bar for the new width. */
const drawn = (page: Page) =>
  page.evaluate(
    () =>
      new Promise((done) => {
        requestAnimationFrame(() => requestAnimationFrame(done));
      }),
  );

for (const language of ["en", "es", "fr", "ms", "ta", "vi"])
  test(`WEB-E2E-383 the bar lies beside an answer, and its line breaks no word (${language})`, async ({
    page,
  }) => {
    await page.addInitScript((code) => {
      localStorage.setItem("tensorquay-language", code);
    }, language);
    await page.setViewportSize({ width: 1280, height: 800 });
    await signIn(page);
    await page.goto(await createConversation(page));
    // Twice: only an answer with another after it also has the button that goes back to it, so its line is the fullest.
    const footers = page.locator(".turn-footer");
    for (const count of [1, 2]) {
      const input = page.locator("textarea").first();
      // The run changes the file it was given.
      await page
        .locator('input[type="file"]')
        .first()
        .setInputFiles({
          name: "sales.csv",
          mimeType: "text/csv",
          buffer: Buffer.from("month,sales\nMarch,120\n"),
        });
      await expect(page.getByText("sales.csv").last()).toBeVisible();
      await input.fill("Summarise the sales files");
      const send = page.locator('.composer button[type="submit"]');
      await expect(send).toBeEnabled();
      await send.click();
      await expect(footers).toHaveCount(count, { timeout: 20_000 });
    }
    // What it changed, by number, with the way to it.
    await expect(footers.first().locator(".turn-summary")).toContainText("1");
    await expect(footers.first().locator("button")).toHaveCount(2);
    const found: Record<string, string[]> = {};
    const look = async (panel: string) => {
      for (const width of WIDTHS) {
        // Beside the panel only: below this it covers the transcript.
        if (panel && width < 1024) continue;
        await page.setViewportSize({ width, height: 800 });
        await drawn(page);
        const now = await wrong(page);
        if (now.length > 0) found[`${width}${panel}`] = now;
      }
    };
    await look("");
    await page.setViewportSize({ width: 1280, height: 800 });
    await page
      .locator(".conversation-bar button", {
        has: page.locator('svg[class*="lucide-folder"]'),
      })
      .click();
    await expect(page.locator("aside.files-panel")).toBeVisible();
    await look(" with the panel");
    // The panel as wide as it goes, which leaves the narrowest column.
    await page.setViewportSize({ width: 1280, height: 800 });
    const panel = page.locator("aside.files-panel");
    await panel.getByRole("button", { name: "reports" }).click();
    await panel.getByRole("button", { name: /^brief\.pdf/ }).click();
    await panel
      .locator("button", { has: page.locator('svg[class*="lucide-maximize"]') })
      .click();
    await expect(panel).toHaveAttribute("data-split", "split");
    const edge = page.locator('.files-divider[role="separator"]');
    await edge.focus();
    // From the widest panel to the narrowest, step by step: the column passes every width between.
    await edge.press("Home");
    await capture(page, `answer-line-${language}`);
    for (let step = 0; step < 60; step += 1) {
      await drawn(page);
      const column = Math.round(
        (await page.locator(".transcript-items").boundingBox())?.width ?? 0,
      );
      const now = await wrong(page);
      if (now.length > 0) found[`a column of ${column}`] = now;
      const before = await edge.getAttribute("aria-valuenow");
      await edge.press("ArrowRight");
      if ((await edge.getAttribute("aria-valuenow")) === before) break;
    }
    expect(found).toEqual({});
  });
