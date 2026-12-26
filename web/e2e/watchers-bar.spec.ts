import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Locator } from "./test";

const style = (locator: Locator, property: string) =>
  locator.evaluate(
    (element, name) => getComputedStyle(element).getPropertyValue(name),
    property,
  );
const NONE = "rgba(0, 0, 0, 0)";

// WEB-E2E-162 (ADR-0042; the 18.5.0 live check): with a task's watchers shown, the transcript scrolls under the Watching
// bar, so the hairline that appears once it scrolls (UI-GUIDELINES, Conversation bar) is under that bar, across the main
// area like the conversation bar's, and none between the two bars; at the top neither has one. Without it a cut line of
// text peeked under the bar.
test("WEB-E2E-162 the hairline moves under the Watching bar once the transcript scrolls under it", async ({
  page,
}) => {
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("Load the long transcript");
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Report 100" })).toBeAttached({
    timeout: 60_000,
  });
  await input.fill("Start a watcher");
  await input.press("Enter");
  const bar = page.locator(".watchers-bar");
  await expect(bar).toContainText("/workspace/watch-chat.sh");
  const header = page.locator(".conversation-bar");
  const section = page.locator(".conversation-page");
  const scroll = page.locator(".transcript-scroll");
  await scroll.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
    element.dispatchEvent(new Event("scroll"));
  });
  await expect(section).toHaveAttribute("data-scrolled", "true");
  await expect.poll(() => style(bar, "border-bottom-color")).not.toBe(NONE);
  expect(await style(bar, "border-bottom-width")).toBe("1px");
  expect(await style(header, "border-bottom-color")).toBe(NONE);
  const [barBox, headerBox] = [
    await bar.boundingBox(),
    await header.boundingBox(),
  ];
  expect(barBox && headerBox).toBeTruthy();
  expect(
    Math.abs((barBox?.width ?? 0) - (headerBox?.width ?? 0)),
  ).toBeLessThanOrEqual(1);
  expect(Math.abs((barBox?.x ?? 0) - (headerBox?.x ?? 0))).toBeLessThanOrEqual(
    1,
  );
  await capture(page, "watchers-bar-scrolled");
  await scroll.evaluate((element) => {
    element.scrollTop = 0;
    element.dispatchEvent(new Event("scroll"));
  });
  await expect(section).toHaveAttribute("data-scrolled", "false");
  await expect.poll(() => style(bar, "border-bottom-color")).toBe(NONE);
  expect(await style(header, "border-bottom-color")).toBe(NONE);
});

// WEB-E2E-189 (backs WEB-U-630): the person reads an answer, then presses Stop watchers: the line that says so stands
// below that answer, where it happened, live and after a reload.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-189 a watcher stopped after an answer is said below it ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    await page.goto(await createConversation(page));
    const input = page.getByLabel("Message", { exact: true });
    await input.fill("Start a watcher");
    await input.press("Enter");
    await expect(page.getByText(/^Watcher w1 started/)).toBeVisible();
    const turn = page.getByRole("article", { name: "Turn" }).last();
    const answer = turn.locator(".markdown-answer");
    await expect(answer).toHaveText("I watch the chat now.");

    await page.getByRole("button", { name: "Stop watchers" }).click();
    const below = async () => {
      const said = turn.getByText("Watcher w1 was stopped with Stop watchers.");
      await expect(said).toBeVisible();
      const [line, words] = [
        await said.boundingBox(),
        await answer.boundingBox(),
      ];
      if (!line || !words) throw new Error("nothing to measure");
      expect(line.y).toBeGreaterThanOrEqual(words.y + words.height);
    };
    await below();
    await capture(page, `watcher-stopped-${width}`);
    await page.reload();
    await below();
  });

// WEB-E2E-271 (backs WEB-U-800, decided on 25 Dec 2026): on a phone the watchers take one line, the count with Stop
// watchers beside it, and a tap on the count shows the command. French has the longest words of the two.
test.describe("on a phone", () => {
  test.use({ hasTouch: true, isMobile: true });
  for (const [width, language] of [
    [390, "en"],
    [320, "en"],
    [390, "fr"],
  ] as const)
    test(`WEB-E2E-271 the watchers stand on one line, their command a tap away ${width} ${language}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 844 });
      await signIn(page);
      await page.goto(await createConversation(page));
      const input = page.getByLabel("Message", { exact: true });
      await input.fill("Start a watcher");
      await page.getByRole("button", { name: "Send", exact: true }).tap();
      const bar = page.locator(".watchers-bar");
      await expect(bar).toBeVisible();
      await page.evaluate(
        (code) => localStorage.setItem("tensorquay-language", code),
        language,
      );
      await page.reload();
      const words = bar.locator(".word-hint button");
      const stop = bar.locator(":scope > button");
      await expect(words).toHaveText(
        language === "fr" ? /^Observateurs actifs\s: 1$/ : "Watching: 1",
      );
      const [line, button, whole] = [
        await words.boundingBox(),
        await stop.boundingBox(),
        await bar.boundingBox(),
      ];
      if (!line || !button || !whole) throw new Error("nothing to measure");
      const middle = (box: { y: number; height: number }) =>
        box.y + box.height / 2;
      expect(Math.abs(middle(line) - middle(button))).toBeLessThanOrEqual(2);
      expect(button.x).toBeGreaterThanOrEqual(line.x + line.width);
      expect(button.x + button.width).toBeLessThanOrEqual(width);
      // No second line: the bar is as high as its button, its padding and its hairline.
      expect(whole.height).toBeLessThanOrEqual(button.height + 8);
      const tip = page.locator(".action-tooltip");
      await expect(tip).toHaveCount(0);
      await words.tap();
      await expect(tip).toContainText("/workspace/watch-chat.sh");
      await expect(tip).toBeInViewport({ ratio: 1 });
      await capture(page, `watchers-one-line-${width}-${language}`);
      await page.locator(".transcript-scroll").tap();
      await expect(tip).toHaveCount(0);
      await expect(stop).toBeVisible();
    });

  // Tamil's words are too long for one line: the button goes below, its words under the count's.
  test("WEB-E2E-271 where the words need two lines, the button's stand under the count 390 ta", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 390, height: 844 });
    await signIn(page);
    await page.goto(await createConversation(page));
    await page.getByLabel("Message", { exact: true }).fill("Start a watcher");
    await page.getByRole("button", { name: "Send", exact: true }).tap();
    const bar = page.locator(".watchers-bar");
    await expect(bar).toBeVisible();
    await page.evaluate(() =>
      localStorage.setItem("tensorquay-language", "ta"),
    );
    await page.reload();
    await expect(page.locator("html")).toHaveAttribute("lang", "ta");
    await expect(bar).toBeVisible();
    const count = await bar.locator(".word-hint button").boundingBox();
    const words = await bar.locator(".button-label").boundingBox();
    if (!count || !words) throw new Error("nothing to measure");
    expect(words.y).toBeGreaterThanOrEqual(count.y + count.height);
    expect(Math.abs(words.x - count.x)).toBeLessThanOrEqual(1);
    // The page cuts off what lies outside its column: the button is whole, its focus ring too.
    const stop = bar.locator(":scope > button");
    await expect(stop).toBeInViewport({ ratio: 1 });
    await stop.focus();
    const cut = await stop.evaluate((node) => {
      const style = getComputedStyle(node);
      const ring =
        parseFloat(style.outlineWidth) + parseFloat(style.outlineOffset);
      const own = node.getBoundingClientRect();
      const page = node.closest(".conversation-page")!.getBoundingClientRect();
      return Math.max(page.left - own.left, own.right - page.right) + ring;
    });
    expect(cut).toBeLessThanOrEqual(0);
    await capture(page, "watchers-two-lines-390-ta");
  });
});
