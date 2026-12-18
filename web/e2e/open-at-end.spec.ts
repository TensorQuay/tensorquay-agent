import type { Page } from "@playwright/test";

import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

type Frame = { at: number; height: number; gap: number; turns: number };
const TURNS = 100;
/** Why a message failed to start: on the message in the tab that sent it, above the task in one opened later. */
const whyNotSent = (page: Page) =>
  page
    .locator(".user-message p")
    .filter({ hasText: "The agent stopped while starting. Send a message" });

/** Records every painted frame that has a scrolling transcript: how much of the task it shows, and how far off the end. */
async function record(page: Page) {
  await page.addInitScript(() => {
    const frames: Frame[] = [];
    (window as unknown as { __frames: Frame[] }).__frames = frames;
    const tick = () => {
      const view = document.querySelector<HTMLElement>(".transcript-scroll");
      if (view && view.scrollHeight > view.clientHeight)
        frames.push({
          at: performance.now(),
          height: view.scrollHeight,
          gap: view.scrollHeight - view.clientHeight - view.scrollTop,
          turns: view.querySelectorAll(".user-message").length,
        });
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  });
}

/** A connection on which the replay arrives over many frames, as it does from a real gateway. */
async function slow(page: Page) {
  const network = await page.context().newCDPSession(page);
  await network.send("Network.enable");
  await network.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 20,
    downloadThroughput: 512 * 1024,
    uploadThroughput: 512 * 1024,
  });
}

async function loaded(page: Page, timeout = 60_000) {
  await expect(page.getByRole("heading", { name: "Report 100" })).toBeAttached({
    timeout,
  });
}

/** Since `from`, no frame showed part of the task, and the last one is at its end. */
async function openedAtItsEnd(page: Page, name: string, from = 0, cards = 0) {
  await loaded(page, 180_000);
  await page.waitForTimeout(1_000);
  const frames = (
    await page.evaluate(
      () => (window as unknown as { __frames: Frame[] }).__frames,
    )
  ).filter((frame) => frame.at >= from && frame.turns > 0);
  const partial = frames.filter((frame) => frame.turns < TURNS);
  const turns = [...new Set(partial.map((frame) => frame.turns))];
  const last = frames.at(-1);
  console.log(
    `WEB-E2E-167 ${name}: ${frames.length} frames with the task; ${partial.length} of them with part of its turns ` +
      `(${turns.slice(0, 12).join(",")}), at ${new Set(partial.map((frame) => frame.height)).size} heights; the last ` +
      `one ${last?.gap} px off the end`,
  );
  expect(partial.length, "frames that showed part of the turns").toBe(0);
  expect(last?.turns, "the whole task was shown").toBe(TURNS + cards);
  expect(last?.gap, "the last frame is at the end").toBeLessThanOrEqual(24);
}

// WEB-E2E-167: an existing task opens at its end. The gateway replays a task's history a page at a time; the page must
// not show that history growing and the view running down it (the Product Owner's report, 15 Dec 2026: "when I open an
// existing task the content seems to scroll from the beginning to the end"; docs/design/open-at-end.md). The fake
// front's 100-turn transcript (10,000 events) is opened on a slowed connection, so the replay arrives over many frames
// as it does from a real gateway. On 2dcc101df: 160 frames showed 1, 2, 3 ... of the turns.
for (const [name, after] of [
  ["a task that ended well", []],
  // The gateway says why right after the stream's first frame, before the history.
  ["a task whose last message failed to start", ["Fail before starting"]],
] as const)
  test(`WEB-E2E-167 ${name} opens at its end, without its history scrolling by`, async ({
    page,
    context,
  }) => {
    test.setTimeout(240_000);
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill("Load the long transcript");
    await input.press("Enter");
    await loaded(page);
    for (const text of after) {
      await input.fill(text);
      await input.press("Enter");
      await expect(whyNotSent(page)).toBeVisible();
    }

    const reader = await context.newPage();
    await record(reader);
    await slow(reader);
    await reader.goto(url);
    // A message that failed to start is a message of its own, on its card (WEB-U-637), and said there once.
    await openedAtItsEnd(reader, name, 0, after.length);
    await expect(whyNotSent(reader)).toHaveCount(after.length);
  });

test("WEB-E2E-167 a task started in this tab opens at its end when the person comes back to it", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await record(page);
  await signIn(page);
  await page.goto("/");
  const input = page.getByRole("textbox").first();
  await input.fill("Load the long transcript");
  await input.press("Enter");
  await page.waitForURL(/\/c\//);
  await loaded(page);
  await page.getByRole("link", { name: "Workspaces" }).click();
  await page.waitForURL(/workspaces/);
  await slow(page);
  const from = await page.evaluate(() => performance.now());
  await page.locator(".conversation-list a").first().click();
  await openedAtItsEnd(page, "a task started in this tab", from);
});

// WEB-E2E-176: a message failed to start and its person opens the task again later, or reloads it. The page still says
// why and what to do; before, only the header's small line was left once the history had replayed.
for (const width of [1280, 320])
  test(`WEB-E2E-176 a task opened again still says why its last message failed to start (${width} px)`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 800 });
    await signIn(page);
    await page.goto(await createConversation(page));
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill("Summarize the workspace");
    await input.press("Enter");
    const status = page.getByLabel("Run status");
    await expect(status).toHaveText(/Done/);
    await input.fill("Fail before starting");
    await input.press("Enter");
    const words = whyNotSent(page);
    await expect(words).toBeVisible();

    await page.reload();
    // The history is there: the first message, which did run.
    const sent = page.getByRole("article", { name: "Your message" });
    await expect(sent.first()).toContainText("Summarize the workspace");
    await expect(words).toBeVisible();
    await expect(words).toBeInViewport();

    // The next message goes, and the words are over.
    await input.fill("Summarize the workspace");
    await input.press("Enter");
    await expect(words).toHaveCount(0);
    await expect(status).toHaveText(/Done/);
    await page.reload();
    await expect(sent).toHaveCount(2);
    await expect(status).toHaveText(/Done/);
    await expect(words).toHaveCount(0);
  });
