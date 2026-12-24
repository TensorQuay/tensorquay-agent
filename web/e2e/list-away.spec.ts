import { capture } from "./evidence";
import { signIn } from "./session";
import { expect, resetFront, test } from "./test";

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["channels"]);
});

// WEB-E2E-239 (backs WEB-U-743, 18.6.2): while the server restarts, the proxy before it answers 502. A list asked for
// then comes by itself once the server is back, with no press on Try again.
for (const [what, path, api, shows] of [
  ["Channels", "/channels", "/api/v1/channels", "New channel"],
  ["Settings, Models", "/settings/models", "/api/v1/admin/routes", "Add route"],
] as const)
  test(`WEB-E2E-239 ${what} comes back by itself after a 502`, async ({
    page,
  }) => {
    await signIn(page);
    let back = false;
    let asked = 0;
    await page.route(
      (url) => url.pathname === api,
      (route) => {
        if (back) return route.fallback();
        asked += 1;
        return route.fulfill({ status: 502, body: "Bad Gateway" });
      },
    );
    await page.goto(path);
    const again = page.getByRole("main").getByRole("button", {
      name: "Try again",
    });
    await expect(again).toBeVisible();
    await capture(page, `list-away-${api.split("/").at(-1)}`);
    back = true;
    await page.waitForTimeout(12_000);
    await capture(page, `list-12s-after-the-return-${api.split("/").at(-1)}`);
    await expect(again).toHaveCount(0);
    await expect(
      page.getByRole("main").getByText(shows, { exact: true }),
    ).toBeVisible();
    expect(asked).toBeLessThan(10);
  });
