import { PRICING, pageProblems } from "./channel-page";
import { signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-190: the front answers for a person who is taken out of the channel while its page is open, as the gateway
// does: the stream ends, and everything of the channel is 404 until they are added back.
for (const width of [390, 1280] as const)
  test(`WEB-E2E-190 taken out of an open channel, and added back, at ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await signIn(page);
    const gateway = { out: false };
    await page.route(
      (url) => url.pathname.startsWith(`/api/v1${PRICING}`),
      async (route) => {
        if (gateway.out)
          return route.fulfill({
            status: 404,
            json: {
              error: {
                code: "not_found",
                message: "not found",
                retryable: false,
              },
            },
          });
        // A stream that ends at once: the browser opens it again after a second, and so meets the refusal.
        if (new URL(route.request().url()).pathname.endsWith("/events"))
          return route.fulfill({
            contentType: "text/event-stream",
            body: "retry: 1000\n\n",
          });
        return route.continue();
      },
    );
    await page.goto(PRICING);
    const log = page.getByRole("list", { name: "Channel log" });
    const box = page
      .getByRole("form", { name: "Post to the channel" })
      .getByRole("textbox");
    await expect(log).toBeVisible();
    await box.fill("Half a thought");

    gateway.out = true;
    // The page's own region: Next's route announcer is an alert too, outside it.
    await expect(page.getByRole("main").getByRole("alert")).toHaveText(
      "This channel doesn't exist, or you can't see it.",
    );
    await expect(log).toHaveCount(0);
    await expect(box).toHaveCount(0);
    await expect(
      page.getByRole("link", { name: "Go to channels" }),
    ).toBeVisible();
    expect(await pageProblems(page, `taken out ${width}`)).toEqual([]);

    gateway.out = false;
    // They come back to the tab.
    await page.evaluate(() => {
      window.dispatchEvent(new Event("visibilitychange"));
    });
    await expect(log).toBeVisible();
    await expect(box).toHaveValue("Half a thought");
    await box.fill("Half a thought, and the other half");
    await expect(box).toHaveValue("Half a thought, and the other half");
  });
