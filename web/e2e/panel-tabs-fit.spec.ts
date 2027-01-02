import { randomUUID } from "node:crypto";

import { signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-384 (found by the owner of an installation on 29 Dec 2026): a Desktop task that has loaded instructions has four
// views beside the talk. The last one, Screen, was cut off to "Sc", and nothing said that the strip goes on.
async function open(page: Page, language: string) {
  const response = await page.request.post("/api/v1/conversations", {
    headers: { "Idempotency-Key": randomUUID() },
    data: {
      title: "Answer the channel",
      model_route: "local",
      template: "desktop",
    },
  });
  expect(response.status()).toBe(201);
  const { id } = (await response.json()) as { id: string };
  await page.goto(`/c/${encodeURIComponent(id)}`);
  const box = page.locator(".composer textarea");
  await box.fill("Load the context");
  await box.press("Enter");
  await expect(page.locator("article.conversation-turn")).toHaveCount(1);
  await page.evaluate(
    (code) => localStorage.setItem("tensorquay-language", code),
    language,
  );
  await page.reload();
  await expect(page.locator("html")).toHaveAttribute("lang", language);
}

/** Each tab of the panel with how much of it shows, in percent. */
const shown = (page: Page) =>
  page.locator(".files-panel [role=tablist]").evaluate((strip) => {
    const place = strip.getBoundingClientRect();
    return [...strip.querySelectorAll("[role=tab]")].map((tab) => {
      const box = tab.getBoundingClientRect();
      const seen =
        Math.min(box.right, place.right) - Math.max(box.left, place.left);
      return `${tab.textContent} ${Math.round((100 * Math.max(0, seen)) / box.width)}`;
    });
  });

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["desktop"]);
});

test.use({ hasTouch: true });
for (const width of [1280, 1440, 390, 360] as const)
  for (const language of [
    "en",
    "es",
    "fr",
    "ja",
    "ko",
    "ms",
    "ta",
    "th",
    "vi",
    "zh-Hans",
  ] as const)
    test(`WEB-E2E-384 every view's name shows whole, ${width} ${language}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 844 });
      await signIn(page);
      await open(page, language);
      const panel = page.locator(".files-panel");
      if (!(await panel.isVisible()))
        await page
          .locator('button[aria-controls][aria-expanded="false"]')
          .last()
          .click();
      await expect(panel.getByRole("tab")).toHaveCount(3);
      const tabs = await shown(page);
      console.log(`TABS ${width} ${language}: ${tabs.join(" | ")}`);
      await panel.screenshot({
        path: `test-results/tabs-${width}-${language}.png`,
      });
      expect(tabs.filter((tab) => !tab.endsWith(" 100"))).toEqual([]);
      // Where there is room, each name has its 12 px on both sides: the pill never clings to the word.
      if (width >= 1280 && language === "en")
        expect(
          await panel.getByRole("tab").evaluateAll((all) =>
            all.map((tab) => {
              const words = document.createRange();
              words.selectNodeContents(tab);
              const [box, word] = [
                tab.getBoundingClientRect(),
                words.getBoundingClientRect(),
              ];
              return [word.left - box.left, box.right - word.right].map(
                Math.round,
              );
            }),
          ),
        ).toEqual([
          [12, 12],
          [12, 12],
          [12, 12],
        ]);
    });
