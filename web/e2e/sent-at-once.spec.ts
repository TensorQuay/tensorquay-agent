import type { Page } from "@playwright/test";

import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// Found on 27 December 2026 on the real stack: a long, idle task was opened and written to at once. As its history came
// in, the message went from the page until the page next read the gateway's list, which keeps every message. The fake
// front's 100-turn task is opened in a second tab on a slowed connection, so its history takes seconds.
const LAST = { name: "Report 100" };
/** What each painted frame showed of the message: how often in the talk, and whether it stood in the box. */
type Shown = { talk: number; box: boolean };

/** The task open in a second tab, on a slow line, before any of its history is there. */
async function openedSlowly(page: Page) {
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.fill("Load the long transcript");
  await input.press("Enter");
  await expect(page.getByRole("heading", LAST)).toBeAttached({
    timeout: 60_000,
  });
  // Nothing goes on in it.
  await expect(page.getByLabel("Run status")).toHaveText("Done");
  const reader = await page.context().newPage();
  const network = await page.context().newCDPSession(reader);
  await network.send("Network.enable");
  await network.send("Network.emulateNetworkConditions", {
    offline: false,
    latency: 20,
    downloadThroughput: 512 * 1024,
    uploadThroughput: 512 * 1024,
  });
  return { reader, url, id: url.slice("/c/".length) };
}

/** Writes the message and sends it at once, and keeps what every frame painted from then on shows of it. */
async function sendsAtOnce(reader: Page, text: string) {
  const box = reader.getByRole("textbox", { name: "Message", exact: true });
  await box.fill(text);
  await reader.evaluate((wanted) => {
    const frames: Shown[] = [];
    (window as unknown as { __shown: Shown[] }).__shown = frames;
    const paint = new MessageChannel();
    paint.port1.onmessage = () => {
      const talk = [...document.querySelectorAll(".user-message")].filter(
        (message) =>
          message.querySelector(".message-text")?.textContent === wanted,
      ).length;
      const area =
        document.querySelector<HTMLTextAreaElement>(".composer textarea");
      frames.push({ talk, box: area?.value === wanted });
    };
    const tick = () => {
      paint.port2.postMessage(0);
      requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }, text);
  await box.press("Enter");
  await expect(
    reader.locator(".user-message .message-text").getByText(text),
  ).toBeVisible();
  // Control: it went out while the history was still on its way.
  await expect(reader.getByRole("heading", LAST)).toHaveCount(0);
  return box;
}

/** The frames from the first that showed the message in the talk. */
async function since(reader: Page) {
  const frames = await reader.evaluate(
    () => (window as unknown as { __shown: Shown[] }).__shown,
  );
  return frames.slice(frames.findIndex(({ talk }) => talk > 0));
}
/** The message waits a while on the page with its whole history, then gets its slot. */
async function letGo(page: Page, id: string, stages: number) {
  if (stages > 0) await page.waitForTimeout(1_000);
  for (let stage = 0; stage < stages; stage += 1) {
    const answer = await page.request.post(
      `/api/v1/conversations/${id}/_fixture/admission`,
    );
    expect(answer.status()).toBe(200);
  }
}
const historyIsIn = (reader: Page) =>
  expect(reader.getByRole("heading", LAST)).toBeAttached({ timeout: 60_000 });
const mine = (reader: Page, text: string) =>
  reader.locator(".user-message .message-text").getByText(text);

// WEB-E2E-288 (backs WEB-U-830): there at every painted frame, once, until its own turn is in and after.
for (const [name, text, stages] of [
  ["a run takes at once", "Also list the tests.", 0],
  // It waits until the test lets it go, long after the history is in.
  ["waits for a free slot", "Wait for a free slot", 4],
] as const)
  test(`WEB-E2E-288 a message sent at once to a long task stays on the page: one that ${name}`, async ({
    page,
  }) => {
    test.setTimeout(240_000);
    const { reader, url, id } = await openedSlowly(page);
    await reader.goto(url);
    await sendsAtOnce(reader, text);
    await historyIsIn(reader);
    await letGo(page, id, stages);
    await expect(reader.getByLabel("Run status")).toHaveText("Done", {
      timeout: 30_000,
    });
    await expect(reader.getByText("Sending…", { exact: true })).toHaveCount(0);
    await expect(mine(reader, text)).toHaveCount(1);
    const frames = await since(reader);
    expect(frames.length).toBeGreaterThan(60);
    expect(
      frames.filter(({ talk }) => talk === 0).length,
      "painted frames without the message",
    ).toBe(0);
    expect(
      frames.filter(({ talk }) => talk > 1).length,
      "painted frames with the message twice",
    ).toBe(0);
  });

// WEB-E2E-289 (backs WEB-U-831): its words are back in the box, once, though the history came in before the answer.
test("WEB-E2E-289 a message sent at once and refused once the history is in comes back into the box", async ({
  page,
}) => {
  test.setTimeout(240_000);
  const { reader, url } = await openedSlowly(page);
  let refuse = () => undefined as void;
  const answered = new Promise<void>((resolve) => (refuse = resolve));
  await reader.route("**/messages", async (route) => {
    if (route.request().method() !== "POST") return route.fallback();
    await answered;
    return route.fulfill({
      status: 429,
      json: {
        error: { code: "rate_limited", message: "No.", retryable: true },
      },
    });
  });
  await reader.goto(url);
  const text = "Also list the tests.";
  const box = await sendsAtOnce(reader, text);
  await historyIsIn(reader);
  await expect(mine(reader, text)).toHaveCount(1);
  refuse();
  await expect(box).toHaveValue(text);
  await expect(box).toBeEnabled();
  await expect(
    reader.getByRole("button", { name: "Retry message" }),
  ).toBeVisible();
  // In the box, and so not in the talk as well (WEB-U-781).
  await expect(mine(reader, text)).toHaveCount(0);
  const lost = (await since(reader)).filter(
    (frame) => frame.talk === 0 && !frame.box,
  );
  expect(lost.length, "painted frames with the words nowhere").toBe(0);
});

// Accepted, and then its environment doesn't start: the gateway keeps it with why, and its card is its place (WEB-U-637).
for (const [name, text, stages] of [
  ["at once", "Fail before starting", 0],
  // Long after the history is in.
  ["after a wait for a slot", "Fail before starting, after a wait", 4],
] as const)
  test(`WEB-E2E-289 a message sent at once and accepted whose environment fails ${name} stands on its card`, async ({
    page,
  }) => {
    test.setTimeout(240_000);
    const { reader, url, id } = await openedSlowly(page);
    await reader.goto(url);
    const box = await sendsAtOnce(reader, text);
    await historyIsIn(reader);
    await letGo(page, id, stages);
    await expect(
      reader.getByRole("button", { name: "Send again" }),
    ).toBeVisible();
    await expect(box).toHaveValue("");
    await expect(mine(reader, text)).toHaveCount(1);
    await expect(reader.getByText("Sending…", { exact: true })).toHaveCount(0);
    const frames = await since(reader);
    expect(
      frames.filter(({ talk }) => talk === 0).length,
      "painted frames with the words nowhere",
    ).toBe(0);
    expect(
      frames.filter(({ talk }) => talk > 1).length,
      "painted frames with the message twice",
    ).toBe(0);
  });
