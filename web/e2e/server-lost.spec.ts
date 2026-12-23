import { capture } from "./evidence";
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
    // Within seconds the app knows that no request gets through, and says so where the button was pressed.
    const reload = bar.getByRole("button", { name: "Reload the page" });
    await expect(reload).toBeVisible({ timeout: 10_000 });
    await expect(bar.getByRole("alert")).toHaveText(
      "The watchers weren’t stopped.",
    );
    await expect(
      page.getByRole("alert").filter({ hasText: CUT_OFF }),
    ).toHaveCount(1);
    await expect(reload).toBeInViewport({ ratio: 1 });
    // The app's own notice is whole too: a long sentence wraps, it isn't cut.
    expect(
      await page
        .locator(".toast-message")
        .evaluate((said) => said.scrollWidth <= said.clientWidth),
    ).toBe(true);
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    ).toBe(true);
    await capture(page, `cut-off-${width}`);

    await page.unroute(cut);
    await reload.click();
    await expect(box).toHaveValue("Ask the warehouse about the oak table");
    await bar.getByRole("button", { name: "Stop watchers" }).click();
    await expect(bar).toHaveCount(0);
  });
