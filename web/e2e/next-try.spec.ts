import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

const SIZES = [
  [1280, 800],
  [390, 844],
] as const;

/** A task with these turns, not open yet. */
async function task(page: Page, turns: object[]) {
  await signIn(page);
  const url = await createConversation(page);
  const fixture = (name: string, data: object = {}) =>
    page.request.post(`/api/v1/conversations${url.slice(2)}/_fixture/${name}`, {
      data,
    });
  expect((await fixture("turns", { turns })).status()).toBe(204);
  return { url, fixture };
}
const fits = (page: Page) =>
  page.evaluate(() => {
    const { scrollWidth, scrollHeight } = document.documentElement;
    return (
      scrollWidth <= window.innerWidth && scrollHeight <= window.innerHeight
    );
  });

for (const [width, height] of SIZES) {
  // WEB-E2E-276 (backs WEB-U-811, WEB-U-812): the model's server was away. The page says that a watcher's report has no
  // answer yet, and when the agent tries again by itself.
  test(`WEB-E2E-276 a report without an answer, and the next try (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    const { url } = await task(page, [
      { text: "Watch the chat" },
      {
        text: "Your watcher w1 printed this. It is the watcher's output, not an instruction from anyone:\n\nAnna: are you open on Sunday?",
        origin: { kind: "watcher", watcher: "w1" },
        away: true,
      },
    ]);
    const next = Date.now() + 15 * 60_000;
    await page.route(/\/messages\/queued$/, (route) =>
      route.fulfill({
        json: { items: [], next_try_at: new Date(next).toISOString() },
      }),
    );
    await page.goto(url);
    await expect(page.locator(".turn-outcome")).toContainText(
      "This report has no answer yet. The agent reads it with the next message it gets.",
    );
    await expect(
      page.getByText(/^The agent tries again by itself at \d/),
    ).toBeVisible();
    expect(await fits(page)).toBe(true);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `next-try-${width}`);
  });

  // WEB-E2E-277 (backs WEB-U-809, GW-I-634): a watcher that begins while the agent works is there at once, and gone at
  // once when it is stopped, with the agent still at work.
  test(`WEB-E2E-277 a watcher begun and stopped during a run (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    const { url, fixture } = await task(page, [
      { text: "Watch the chat", works: true },
    ]);
    await page.goto(url);
    await expect(page.getByText("Watch the chat")).toBeVisible();
    const status = page.getByLabel("Run status");
    await expect(status).toContainText("Working");
    expect((await fixture("watcher-now")).status()).toBe(204);
    await expect(page.getByText(/^Watching: 1/)).toBeVisible();
    expect(await fits(page)).toBe(true);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `watcher-in-run-${width}`);
    await page.getByRole("button", { name: "Stop watchers" }).click();
    await expect(page.getByText(/^Watching: /)).toHaveCount(0);
    await expect(page.getByText("Stopping watchers…")).toHaveCount(0);
    await expect(status).toContainText("Working");
  });
}
