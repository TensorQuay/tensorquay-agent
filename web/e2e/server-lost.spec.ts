import type { Locator } from "@playwright/test";

import { capture } from "./evidence";
import { settled } from "./motion";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const SAID = /^The server hasn’t answered for a while\./;
/** While the page's live stream goes on, the app knows that the server runs (WEB-U-728). */
const CUT_OFF =
  /^The server is running, but this page can’t reach it any more\./;

// WEB-E2E-188 (backs WEB-U-629): the Product Owner's case of 16 Dec 2026. A browser stops trusting the server's replaced
// certificate, so every request of the open page fails and pressing Try again changes nothing. The app says so by
// itself and offers a page load, after which the browser can ask about the certificate; what was typed is still there.
// Here the requests are cut instead; the certificate itself is checked by hand on each release (the admin guide).
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-188 a server that no longer answers is said, and a reload brings the task back ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.clock.install();
    await signIn(page);
    await page.goto(await createConversation(page));
    const box = page.getByLabel("Message", { exact: true });
    await box.fill("Ask the warehouse about the oak table");

    // The tab is left for a while, the certificate is replaced, and the person comes back to it: no request of this
    // page gets an answer any more.
    const cut = (url: URL) => url.pathname.startsWith("/api/");
    await page.route(cut, (route) => route.abort("connectionfailed"));
    await page.clock.fastForward("02:00");
    await page.evaluate(() =>
      window.dispatchEvent(new Event("visibilitychange")),
    );
    const notice = page.getByRole("alert").filter({ hasText: CUT_OFF });
    await expect(notice).toBeVisible({ timeout: 30_000 });
    await page.clock.fastForward("01:00");
    await expect(notice).toHaveCount(1);
    await capture(page, `server-lost-${width}`);
    const [line, viewport] = [await notice.boundingBox(), page.viewportSize()];
    if (!line || !viewport) throw new Error("nothing to measure");
    expect(line.x).toBeGreaterThanOrEqual(0);
    expect(line.x + line.width).toBeLessThanOrEqual(viewport.width);

    // The page load is the browser's own: it can ask its person, and the server is reached again.
    await page.unroute(cut);
    await notice
      .getByRole("button", { name: "Reload the page", exact: true })
      .click();
    await expect(box).toHaveValue("Ask the warehouse about the oak table");
    await expect(notice).toHaveCount(0);
  });

test("WEB-E2E-188 the notice goes by itself when the server answers again", async ({
  page,
}) => {
  await signIn(page);
  await page.goto(await createConversation(page));
  const cut = (url: URL) => url.pathname.startsWith("/api/");
  await page.route(cut, (route) => route.abort("connectionfailed"));
  await page.getByRole("link", { name: "Workspaces" }).click();
  const notice = page.getByRole("alert").filter({ hasText: SAID });
  await expect(notice).toBeVisible({ timeout: 30_000 });
  await page.unroute(cut);
  await expect(notice).toHaveCount(0, { timeout: 10_000 });
});

// WEB-E2E-228 (backs WEB-U-728 and WEB-U-729): the Product Owner's case of 23 Dec 2026. A page left open overnight goes on
// showing what a watcher prints, on the connection it has, while its server's certificate was renewed: Stop watchers
// and the sidebar fail, and both asked to try again, which could never help. Now Reload stands where the person looks.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-228 a stop that can't get through offers the reload beside it ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    await page.goto(await createConversation(page));
    const box = page.getByLabel("Message", { exact: true });
    await box.fill("Start a watcher");
    await box.press("Enter");
    const bar = page.locator(".watchers-bar");
    await expect(bar).toContainText("Watching: 1");
    await box.fill("Ask the warehouse about the oak table");

    const cut = (url: URL) => url.pathname.startsWith("/api/");
    await page.route(cut, (route) => route.abort("connectionfailed"));
    await bar.getByRole("button", { name: "Stop watchers" }).click();
    await expect(bar.getByRole("alert")).toHaveText(
      "The watchers weren’t stopped. Try again.",
    );
    // Within seconds the app knows that no request gets through, and says so in the band above; the bar says only what
    // failed, and offers the reload itself once the band is closed (WEB-E2E-242).
    const notice = page.getByRole("alert").filter({ hasText: CUT_OFF });
    await expect(notice).toHaveCount(1, { timeout: 10_000 });
    await expect(bar.getByRole("alert")).toHaveText(
      "The watchers weren’t stopped.",
    );
    const reload = bar.getByRole("button", { name: "Reload the page" });
    await expect(bar.getByRole("button")).toHaveCount(0);
    await expect(
      // Its Dismiss is named by the whole sentence, which ends in the same words.
      notice.getByRole("button", { name: "Reload the page", exact: true }),
    ).toBeInViewport({ ratio: 1 });
    // The app's own notice is whole too: a long sentence wraps, it isn't cut.
    expect(
      await notice
        .getByText(CUT_OFF)
        .evaluate((said) => said.scrollWidth <= said.clientWidth),
    ).toBe(true);
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    ).toBe(true);
    await capture(page, `cut-off-${width}`);
    await notice.getByRole("button", { name: /^Dismiss/ }).click();
    await expect(reload).toBeInViewport({ ratio: 1 });

    await page.unroute(cut);
    await reload.click();
    await expect(box).toHaveValue("Ask the warehouse about the oak table");
    await bar.getByRole("button", { name: "Stop watchers" }).click();
    await expect(bar).toHaveCount(0);
  });

// WEB-E2E-242 (backs WEB-U-750; decided on 24 Dec 2026): the lasting notice lay over the message box and the account's
// name. It is a band now, under a task's header or at the top of the main area, and covers nothing.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const) {
  const cut = (url: URL) => url.pathname.startsWith("/api/");
  const top = async (of: Locator) => (await of.boundingBox())?.y ?? NaN;
  const bottom = async (of: Locator) => {
    const box = await of.boundingBox();
    return box ? box.y + box.height : NaN;
  };

  test(`WEB-E2E-242 the band stands under the task's header, and a reader keeps their place ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await page.goto(await createConversation(page));
    const box = page.getByLabel("Message", { exact: true });
    await box.fill(`Stream Markdown ${"unbroken".repeat(400)}`);
    await page.getByRole("button", { name: "Send" }).click();
    await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
      timeout: 20_000,
    });
    // The reader is in the middle of the transcript, not at its end.
    const transcript = page.getByRole("region", {
      name: "Transcript",
      exact: true,
    });
    await transcript.hover();
    await page.mouse.wheel(0, -300);
    await expect(
      page.getByRole("button", { name: /^Jump to latest/ }),
    ).toBeVisible();
    await page.waitForTimeout(500);
    const line = () =>
      transcript.evaluate(
        (scroller) =>
          scroller.firstElementChild?.getBoundingClientRect().top ?? NaN,
      );
    const before = await line();

    await page.route(cut, (route) => route.abort("connectionfailed"));
    await page.evaluate(() =>
      window.dispatchEvent(new Event("visibilitychange")),
    );
    const notice = page.getByRole("alert").filter({ hasText: CUT_OFF });
    await expect(notice).toHaveCount(1, { timeout: 30_000 });
    await settled(page);
    await capture(page, `band-task-${width}`);
    expect(await top(notice)).toBeGreaterThanOrEqual(
      await bottom(page.locator(".conversation-bar")),
    );
    expect(await bottom(notice)).toBeLessThanOrEqual(await top(transcript));
    // One line above the band, its own, not the header's a few pixels over it.
    expect(
      await page
        .locator(".conversation-bar")
        .evaluate((bar) => getComputedStyle(bar).borderBottomColor),
    ).toBe("rgba(0, 0, 0, 0)");
    expect(Math.abs((await line()) - before)).toBeLessThanOrEqual(1);
    if (width === 390) {
      // The files panel lies over a phone's task, from the band's end.
      const files = page.getByRole("button", { name: /files/i }).first();
      await files.click();
      const panel = page.locator(".files-panel");
      await expect(panel).toBeVisible();
      await settled(page);
      await capture(page, `band-files-${width}`);
      expect(await top(panel)).toBeGreaterThanOrEqual(
        (await bottom(notice)) - 1,
      );
      await files.click();
      await expect(panel).toHaveCount(0);
    }

    await notice.getByRole("button", { name: /^Dismiss/ }).click();
    await expect(notice).toHaveCount(0);
    expect(Math.abs((await line()) - before)).toBeLessThanOrEqual(1);
  });

  test(`WEB-E2E-242 the band stands at the top of a page without a task's header ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    await page.goto("/workspaces");
    const main = page.locator("#main");
    await expect(main.getByRole("heading", { level: 1 })).toBeVisible();
    await page.route(cut, (route) => route.abort("connectionfailed"));
    await page.evaluate(() =>
      window.dispatchEvent(new Event("visibilitychange")),
    );
    const notice = page.getByRole("alert").filter({ hasText: SAID });
    await expect(notice).toBeVisible({ timeout: 30_000 });
    await settled(page);
    await capture(page, `band-page-${width}`);
    expect(await top(notice)).toBeLessThanOrEqual(1);
    expect(await bottom(notice)).toBeLessThanOrEqual((await top(main)) + 1);
    // The sidebar says what failed without a second button; in a phone's drawer, over the band, it keeps its own.
    if (width === 390)
      await page.getByRole("button", { name: "Open navigation" }).click();
    const list =
      width === 390 ? page.getByRole("dialog") : page.locator(".app-sidebar");
    await expect(
      list.getByRole("button", { name: "Reload the page" }),
    ).toHaveCount(width === 390 ? 1 : 0);
  });
}
