import type { Page } from "@playwright/test";

import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// Found on 27 December 2026 on the real stack: a new task's first message stood on the page twice, "Starting…" and
// "Sending…", from the moment its environment was up until a run took it. Looking at the page now and then misses such a
// moment, so every painted frame is counted.
const TEXT = "Wait for the environment";
type Shown = { talk: number; status: string };
type Counted = { __shown: Shown[] };

/** From now on, or from the page's load, keeps how often each painted frame shows the message in the talk. */
const count = (wanted: string) => {
  const frames: Shown[] = [];
  (window as unknown as Counted).__shown = frames;
  const paint = new MessageChannel();
  paint.port1.onmessage = () => {
    const standing = [...document.querySelectorAll(".user-message")].filter(
      (message) =>
        message.querySelector(".message-text")?.textContent === wanted,
    );
    frames.push({
      talk: standing.length,
      status: standing
        .map((message) => message.textContent.replace(wanted, ""))
        .join(" | "),
    });
  };
  const tick = () => {
    paint.port2.postMessage(0);
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
};
const frames = (page: Page) =>
  page.evaluate(() => (window as unknown as Counted).__shown);

/** Some frames of the page as it is now, so that no stage passes unseen. */
async function looked(...pages: Page[]) {
  for (const page of pages) {
    const before = (await frames(page)).length;
    await expect
      .poll(async () => (await frames(page)).length)
      .toBeGreaterThan(before + 20);
  }
}
const message = (page: Page) =>
  page.locator(".user-message .message-text").getByText(TEXT, { exact: true });
const box = (page: Page) =>
  page.getByRole("textbox", { name: "Message", exact: true });

const fixture = async (page: Page, id: string, name: string) => {
  const answer = await page.request.post(
    `/api/v1/conversations/${id}/_fixture/${name}`,
  );
  expect(answer.status()).toBe(200);
};

/** The environment comes up, then a run takes the message and answers it; each stage is looked at. */
async function untilAnswered(id: string, ...pages: [Page, ...Page[]]) {
  await looked(...pages);
  await fixture(pages[0], id, "admission");
  await looked(...pages);
  await fixture(pages[0], id, "admission");
  for (const page of pages)
    await expect(page.getByLabel("Run status")).toHaveText("Done", {
      timeout: 30_000,
    });
  await looked(...pages);
}

/** Every frame from the first that shows it has it once; what the others showed is named. */
async function once(page: Page, who: string) {
  const all = await frames(page);
  const from = all.slice(all.findIndex(({ talk }) => talk > 0));
  expect(from.length).toBeGreaterThan(60);
  const wrong = from.filter(({ talk }) => talk !== 1);
  expect
    .soft(
      [...new Set(wrong.map(({ talk, status }) => `${talk} times: ${status}`))],
      `${who}: ${wrong.length} of ${from.length} painted frames without the message once`,
    )
    .toEqual([]);
}

async function second(page: Page, path: string) {
  const other = await page.context().newPage();
  await other.addInitScript(count, TEXT);
  await other.goto(path);
  return other;
}

/** The person writes a new task's first message on the start page. */
async function startsTask(page: Page) {
  await signIn(page);
  await page.goto("/");
  await box(page).fill(TEXT);
  await page.evaluate(count, TEXT);
  await box(page).press("Enter");
  await expect(page).toHaveURL(/\/c\/[^/]+$/);
  await expect(message(page).first()).toBeVisible();
  const path = new URL(page.url()).pathname;
  return { path, id: path.slice("/c/".length) };
}

/** A task that has answered before and whose environment rests, open in two tabs. */
async function resting(page: Page) {
  await signIn(page);
  const path = await createConversation(page);
  const id = path.slice("/c/".length);
  await page.goto(path);
  await box(page).fill("Also list the tests.");
  await box(page).press("Enter");
  await expect(page.getByLabel("Run status")).toHaveText("Done", {
    timeout: 30_000,
  });
  const other = await second(page, path);
  await expect(other.getByLabel("Run status")).toHaveText("Done");
  await fixture(page, id, "rest");
  await box(page).fill(TEXT);
  await page.evaluate(count, TEXT);
  return { id, other };
}

// WEB-E2E-290 (backs WEB-U-820): once at every painted frame, from its first until the answer.
test("WEB-E2E-290 a new task's first message stands there once while its environment starts, also in a second tab", async ({
  page,
}) => {
  const { path, id } = await startsTask(page);
  const other = await second(page, path);
  await expect(message(other).first()).toBeVisible();
  await untilAnswered(id, page, other);
  await once(page, "the tab that sent it");
  await once(other, "the second tab");
});

test("WEB-E2E-290 a new task's first message stands there once when the list is read before the stream opens", async ({
  page,
}) => {
  let open = () => undefined as void;
  const listed = new Promise<void>((resolve) => (open = resolve));
  await page.route("**/events*", async (route) => {
    await listed;
    await route.continue();
  });
  const read = page.waitForResponse("**/messages/queued");
  const { id } = await startsTask(page);
  await read;
  await looked(page);
  open();
  await untilAnswered(id, page);
  await once(page, "the tab that sent it");
});

test("WEB-E2E-290 a message to a task whose environment rests stands there once, also in a second tab", async ({
  page,
}) => {
  const { id, other } = await resting(page);
  await box(page).press("Enter");
  await expect(message(page).first()).toBeVisible();
  await expect(message(other).first()).toBeVisible();
  await untilAnswered(id, page, other);
  await once(page, "the tab that sent it");
  await once(other, "the second tab");
});

test("WEB-E2E-290 a message stands there once when the page hears that it waits before its own sending is answered", async ({
  page,
}) => {
  const { id, other } = await resting(page);
  let answer = () => undefined as void;
  const heard = new Promise<void>((resolve) => (answer = resolve));
  await page.route("**/messages", async (route) => {
    const response = await route.fetch();
    await heard;
    await route.fulfill({ response });
  });
  const read = page.waitForResponse("**/messages/queued");
  await box(page).press("Enter");
  await expect(message(page).first()).toBeVisible();
  await read;
  await looked(page, other);
  answer();
  await untilAnswered(id, page, other);
  await once(page, "the tab that sent it");
  await once(other, "the second tab");
});
