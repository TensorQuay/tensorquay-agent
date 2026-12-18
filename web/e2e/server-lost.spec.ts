import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const SAID = /^The server hasn’t answered for a while\./;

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
    const notice = page.getByRole("alert").filter({ hasText: SAID });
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
