import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import { settled } from "./motion";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-193: a message whose environment didn't start is whole on its card, and nowhere else (WEB-U-637).
const TEXT =
  "Fail before starting\n\nA customer asks:\nCan you make 12 oak chairs by Friday?\n" +
  "With the old backs, please. ".repeat(8) +
  "\nThank you, the last line";

async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await settled(page);
  await mkdir(directory, { recursive: true });
  await page.screenshot({ path: join(directory, `unsent-once-${name}.png`) });
}

/** The card's parts that run out of it or the window, and how often the message stands on the page. */
async function onItsCardOnly(page: Page, again: string) {
  const card = page.locator("article.user-message").last();
  await expect(card.getByRole("button", { name: again })).toBeVisible();
  // Neither in the waiting block nor on a line under it (design note waiting-messages).
  await expect(page.locator(".composer-held, .composer-others")).toHaveCount(0);
  await expect(page.locator(".composer textarea")).toHaveValue("");
  await expect(page.getByText("the last line")).toHaveCount(1);
  await expect(card.locator(".message-text")).toHaveJSProperty(
    "textContent",
    TEXT,
  );
  expect(
    await card.evaluate((article) => {
      const within = article.getBoundingClientRect();
      return [...article.querySelectorAll("p, button")]
        .filter((part) => {
          const box = part.getBoundingClientRect();
          return (
            box.left < within.left - 1 ||
            box.right > Math.min(within.right, innerWidth) + 1 ||
            part.scrollWidth > part.clientWidth + 1
          );
        })
        .map((part) => part.textContent);
    }),
  ).toEqual([]);
}

for (const width of [320, 1280])
  test(`WEB-E2E-193 a message whose environment didn't start stands on its card only (${width} px)`, async ({
    page,
    context,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    await page.locator(".composer textarea").fill(TEXT);
    await page.getByRole("button", { name: "Send", exact: true }).click();
    await onItsCardOnly(page, "Send again");
    await capture(page, `sent-${width}`);
    await page.reload();
    await onItsCardOnly(page, "Send again");
    const other = await context.newPage();
    await other.setViewportSize({ width, height: 800 });
    await other.goto(url);
    await onItsCardOnly(other, "Send again");
    for (const [language, again] of [
      ["ta", "மீண்டும் அனுப்பு"],
      ["fr", "Renvoyer"],
    ] as const) {
      await other.evaluate(
        (code) => localStorage.setItem("tensorquay-language", code),
        language,
      );
      await other.reload();
      await onItsCardOnly(other, again);
      await capture(other, `${language}-${width}`);
    }

    // Sent again it goes once, and the other tab's card goes too.
    await page
      .getByRole("button", { name: "Send again" })
      .evaluate((button: HTMLElement) => {
        button.click();
        button.click();
      });
    await expect(page.getByLabel("Run status")).toHaveText(/Done/);
    await expect(page.locator("article.user-message")).toHaveCount(1);
    await expect(other.locator("article.user-message")).toHaveCount(1);
    await expect(page.locator(".composer-held, .composer-others")).toHaveCount(
      0,
    );
  });
