import type { Page } from "@playwright/test";

import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-181 (found 16 Dec 2026 on a slow line, older than 18.5.0). Parts of the app load when they are wanted. Their
// code failed to load for a moment (the line dropped) and the app never asked for it again: Try again showed the same
// failure however often it was pressed, and a phone's menu or the task search took the whole app away with it.
const CODE = "**/_next/static/chunks/**";
const FAILED = "This panel could not be displayed.";

/** A new task with a text typed and not sent, its page's own code all loaded; from here on no more code loads. */
async function withoutCode(page: Page, width: number) {
  await page.setViewportSize({ width, height: 720 });
  await signIn(page);
  await page.goto(await createConversation(page));
  const box = page.getByRole("textbox", { name: "Message", exact: true });
  await expect(box).toBeEnabled();
  await page.waitForLoadState("load");
  return {
    box,
    drop: () => page.route(CODE, (route) => route.abort()),
    back: () => page.unroute(CODE),
  };
}
/** The whole app stays: nothing of it is replaced by the browser framework's own error page. */
const whole = (page: Page) =>
  expect(page.getByText("This page couldn’t load")).toHaveCount(0);

test("WEB-E2E-181 a new task's first turn shows on Try again", async ({
  page,
}) => {
  const { box, drop, back } = await withoutCode(page, 320);
  // The code is asked for when the person goes to the box: it's dropped before that.
  await drop();
  await box.fill("Summarize the workspace.");
  await box.press("Enter");
  const alert = page.getByRole("alert").filter({ hasText: FAILED });
  await expect(alert).toBeVisible();
  const again = page.getByRole("button", { name: "Try again" });
  // Still no line: it says so again, and stays usable.
  await again.click();
  await expect(alert).toBeVisible();
  await back();
  await again.click();
  await expect(
    page.getByRole("article", { name: "Your message" }),
  ).toContainText("Summarize the workspace.");
  await expect(alert).toHaveCount(0);
});

test("WEB-E2E-181 the files panel shows on Try again", async ({ page }) => {
  const { box, drop, back } = await withoutCode(page, 1280);
  await box.fill("Not sent yet");
  await drop();
  await page.getByRole("button", { name: "Files", exact: true }).click();
  const panel = page.getByRole("complementary", { name: "Files" });
  await expect(panel.getByRole("alert")).toHaveText(FAILED);
  await back();
  await panel.getByRole("button", { name: "Try again" }).click();
  await expect(panel.getByRole("alert")).toHaveCount(0);
  await expect(panel.getByRole("tab", { name: "Files" })).toBeVisible();
  await expect(box).toHaveValue("Not sent yet");
});

test("WEB-E2E-181 a phone's menu that can't load leaves the page as it is, and opens the next time", async ({
  page,
}) => {
  const { box, drop, back } = await withoutCode(page, 320);
  await box.fill("Not sent yet");
  await drop();
  const open = page.getByRole("button", { name: "Open navigation" });
  await open.click();
  await expect(page.getByText(FAILED)).toBeVisible();
  await whole(page);
  await expect(box).toHaveValue("Not sent yet");
  await back();
  await open.click();
  await expect(page.getByRole("dialog", { name: "Navigation" })).toBeVisible();
});

test("WEB-E2E-181 Delete task that can't load leaves the page as it is, and asks on Try again", async ({
  page,
}) => {
  const { box, drop, back } = await withoutCode(page, 320);
  await box.fill("Not sent yet");
  const more = page.getByRole("button", { name: /^More actions for/ });
  const item = page.getByRole("menuitem", { name: "Delete task" });
  // The menu itself is here before the line drops.
  await more.click();
  await expect(item).toBeVisible();
  await drop();
  await item.click();
  await expect(page.getByText(FAILED)).toBeVisible();
  await expect(box).toHaveValue("Not sent yet");
  await back();
  await page.getByRole("button", { name: "Try again" }).click();
  await expect(page.getByRole("dialog", { name: "Delete task" })).toBeVisible();
  await page.keyboard.press("Escape");
  await expect(box).toHaveValue("Not sent yet");
});

test("WEB-E2E-181 a failed start says what to do while its reason loads, never a lone full stop", async ({
  page,
}) => {
  const { box } = await withoutCode(page, 320);
  // The first turn's own code is here; what loads after the failure waits.
  await box.fill("Summarize the workspace.");
  await box.press("Enter");
  await expect(
    page.getByRole("button", { name: /^Worked for / }),
  ).toBeVisible();
  const waiting: (() => void)[] = [];
  let held = true;
  await page.route(CODE, async (route) => {
    if (held) await new Promise<void>((resolve) => waiting.push(resolve));
    await route.continue();
  });
  await box.fill("Fail before starting");
  await box.press("Enter");
  const red = page.locator(".user-message p").filter({ hasText: "Not sent." });
  await expect(red).toHaveText("Not sent. Please retry your message.");
  held = false;
  for (const go of waiting) go();
  await expect(red).toContainText("The agent stopped while starting.");
});

// Every notice was one line at every width, so on a phone its words were cut ("This pan…", one letter in Tamil).
for (const [language, words] of [
  ["en", FAILED],
  ["ta", "இந்தப் பலகத்தைக் காட்ட முடியவில்லை."],
] as const)
  test(`WEB-E2E-181 a notice's words are whole on a phone, and it goes by itself (${language})`, async ({
    page,
  }) => {
    const { box, drop } = await withoutCode(page, 320);
    await page.evaluate(
      (code) => localStorage.setItem("tensorquay-language", code),
      language,
    );
    await page.reload();
    const bar = page.locator(".conversation-bar");
    await expect(box.or(page.locator("textarea")).first()).toBeEnabled();
    await page.waitForLoadState("load");
    await drop();
    await bar.getByRole("button").first().click();
    const notice = page.locator(".toast");
    const text = notice.getByText(words);
    await expect(text).toBeVisible();
    expect(
      await text.evaluate(
        (line) =>
          line.scrollWidth <= line.clientWidth &&
          line.scrollHeight <= line.clientHeight,
      ),
    ).toBe(true);
    const edges = await notice.boundingBox();
    expect(edges?.x).toBeGreaterThanOrEqual(0);
    expect((edges?.x ?? 0) + (edges?.width ?? 0)).toBeLessThanOrEqual(320);
    // It lies over the message box, so it doesn't stay until someone closes it.
    await expect(notice).toHaveCount(0, { timeout: 8_000 });
  });
