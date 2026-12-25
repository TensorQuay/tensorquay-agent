import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-269: on a phone a task's conversation never moves sideways. A file's name, an address or a watcher's, a
// task's or a model's name without a space stood out of its line, widened the whole transcript, and a finger pushed
// every line aside, with nothing to bring it back. In WebKit at three phones' widths, over a transcript with every
// kind of item, folded and opened. The page isn't `isMobile`: there Playwright's WebKit has no way to push.
test.use({ browserName: "webkit", hasTouch: true });

const PATH = "x-long-".repeat(20);

const transcript = (page: Page) =>
  page.getByRole("region", { name: "Transcript", exact: true });

/** What stands out past the transcript's right edge, outside a box that scrolls or cuts for itself; its text too. */
const tooWide = (page: Page) =>
  transcript(page).evaluate((scroller) => {
    scroller.scrollLeft = 0;
    const edge = scroller.getBoundingClientRect().left + scroller.clientWidth;
    const found = new Set<string>();
    const look = (element: Element) => {
      const range = document.createRange();
      const boxes = [element.getBoundingClientRect()];
      for (const node of element.childNodes)
        if (node.nodeType === Node.TEXT_NODE) {
          range.selectNodeContents(node);
          boxes.push(range.getBoundingClientRect());
        }
      const cuts = getComputedStyle(element).overflowX !== "visible";
      const right = Math.max(
        ...boxes.slice(0, cuts ? 1 : undefined).map((box) => box.right),
      );
      if (right > edge + 0.5)
        found.add(
          `${element.tagName.toLowerCase()}.${element.className}: ${element.textContent.slice(0, 40)}`,
        );
      if (!cuts) for (const child of element.children) look(child);
    };
    for (const child of scroller.children) look(child);
    return [...found];
  });

/** Pushes the conversation to the left, over its middle, and returns how far it went. */
async function push(page: Page) {
  const box = await transcript(page).boundingBox();
  if (!box) throw new Error("the transcript has no box");
  await page.mouse.move(box.x + box.width / 2, box.y + box.height / 2);
  await page.mouse.wheel(400, 0);
  // A wheel's scroll comes after the call; three frames are enough for one to have been drawn.
  await page.evaluate(
    () =>
      new Promise<void>((done) => {
        let left = 3;
        const next = () =>
          left-- === 0 ? done() : requestAnimationFrame(next);
        next();
      }),
  );
  await page.waitForTimeout(150);
  return transcript(page).evaluate((element) => element.scrollLeft);
}

/** Opens every step, list and note of the transcript, those inside them too. */
async function openAll(page: Page) {
  await expect(async () => {
    const closed = await transcript(page).evaluate((element) => {
      const buttons = element.querySelectorAll<HTMLElement>(
        'button[aria-expanded="false"], details:not([open]) > summary',
      );
      for (const button of buttons) button.click();
      return buttons.length;
    });
    expect(closed).toBe(0);
  }).toPass({ timeout: 10_000 });
}

for (const width of [320, 390, 430])
  test(`WEB-E2E-269 a phone's conversation never moves sideways, at ${width}`, async ({
    page,
    request,
  }) => {
    await resetFront(request, ["agent-teams"]);
    await page.setViewportSize({ width, height: 844 });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    await page
      .getByLabel("Message", { exact: true })
      .fill("Show every kind of item");
    await page.getByRole("button", { name: "Send", exact: true }).click();
    const region = transcript(page);
    await expect(region.locator(".conversation-turn")).toHaveCount(13);
    // A team's log among the turns, its helper's report as long as the rest.
    const task = `/api/v1${url.replace("/c/", "/conversations/")}`;
    expect(
      (await page.request.post(`${task}/team/_fixture/start`)).status(),
    ).toBe(204);
    expect(
      (
        await page.request.post(`${task}/team/_fixture`, {
          data: { report: { from: "researcher", text: PATH } },
        })
      ).status(),
    ).toBe(200);
    await expect(region.locator(".team-line")).toHaveCount(2);
    // The lines that stood out are there.
    await expect(
      region.locator(".transcript-notice", { hasText: "Watcher w1 started" }),
    ).toBeVisible();
    await expect(
      region.locator(".turn-summary", { hasText: "Created Quarterly" }),
    ).toBeVisible();
    await expect(
      region.locator(".origin-label", { hasText: "From task Quarterly" }),
    ).toBeVisible();

    expect.soft(await tooWide(page), "folded").toEqual([]);
    expect.soft(await push(page), "pushed, folded").toBe(0);
    await capture(page, `transcript-sideways-${width}-folded`);
    await openAll(page);
    expect.soft(await tooWide(page), "opened").toEqual([]);
    expect.soft(await push(page), "pushed, opened").toBe(0);
    await capture(page, `transcript-sideways-${width}-opened`);

    // Wide code goes on scrolling in its own box.
    const code = region.locator(".markdown-code pre").first();
    await code.scrollIntoViewIfNeeded();
    await code.hover();
    await page.mouse.wheel(200, 0);
    await expect
      .poll(() => code.evaluate((element) => element.scrollLeft))
      .toBeGreaterThan(0);

    // And should something too wide ever come again, the conversation still stands.
    await region.evaluate((element) => {
      const wide = document.createElement("div");
      wide.style.cssText = "width: 1200px; height: 2000px";
      element.firstElementChild?.append(wide);
      element.scrollTop = element.scrollHeight;
    });
    expect.soft(await push(page), "pushed, with something too wide").toBe(0);
  });

test("WEB-E2E-269 a message that waits for a slot never widens the conversation", async ({
  page,
}) => {
  await page.setViewportSize({ width: 390, height: 844 });
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  await page
    .getByLabel("Message", { exact: true })
    .fill(`Wait for a free slot ${PATH}`);
  await page.getByRole("button", { name: "Send", exact: true }).click();
  await expect(transcript(page).getByText(PATH)).toBeVisible();
  expect.soft(await tooWide(page)).toEqual([]);
  expect.soft(await push(page)).toBe(0);
});
