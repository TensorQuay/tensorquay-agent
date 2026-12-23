import { capture } from "./evidence";
import { signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-235 (18.6.3): Settings › People with many people ends where its list ends. The invite form's empty refusal
// line was placed against the page, not the scrolling area, so the page itself grew by the length of the list and
// scrolled on into an empty window after the last person.
for (const [width, height] of [
  [390, 844],
  [1440, 900],
] as const)
  test(`WEB-E2E-235 a long People list leaves no empty window after it (${width})`, async ({
    page,
  }) => {
    await page.route(/\/api\/v1\/users(\?|$)/, async (route) => {
      if (route.request().method() !== "GET") return route.continue();
      const response = await route.fetch();
      const { items } = (await response.json()) as {
        items: Record<string, unknown>[];
      };
      const many = Array.from({ length: 45 }, (_, index) => ({
        ...items[0],
        id: `01a2a000-0000-7000-8000-${String(index).padStart(12, "0")}`,
        email: `person-${index + 1}@example.invalid`,
      }));
      await route.fulfill({ response, json: { items: [...items, ...many] } });
    });
    await page.setViewportSize({ width, height });
    await signIn(page);
    await page.goto("/settings/people");
    const last = page.getByText("person-45@example.invalid").first();
    await last.scrollIntoViewIfNeeded();
    await expect(last).toBeVisible();
    // Only the list's own area scrolls; the page is as tall as the window.
    expect(
      await page.evaluate(() => {
        const { scrollHeight, clientHeight } = document.documentElement;
        return scrollHeight - clientHeight;
      }),
    ).toBe(0);
    await page.mouse.move(width / 2, height / 2);
    await page.mouse.wheel(0, 20_000);
    await expect
      .poll(() => page.evaluate(() => window.scrollY))
      .toBe(0);
    await capture(page, `people-long-list-${width}`);
  });
