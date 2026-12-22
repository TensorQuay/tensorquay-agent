import { randomUUID } from "node:crypto";

import type { Locator, Page } from "@playwright/test";

import { capture } from "./evidence";
import { signIn } from "./session";
import { expect, resetFront, test } from "./test";

const NETWORK = "The server could not be reached. Please try again.";

/** Cuts the page's next request of `path` before any answer, as Chromium does when a laptop changes its Wi-Fi. */
async function cutOnce(page: Page, path: string) {
  let cuts = 0;
  await page.route(
    (url) => url.pathname === path,
    (route) => (cuts++ ? route.fallback() : route.abort("connectionfailed")),
  );
  return () => cuts;
}

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["agent-teams"]);
});

/** The task list's lead task with two helpers. */
async function lead(page: Page) {
  const listed = await page.request.get("/api/v1/conversations?scope=top");
  const { items } = (await listed.json()) as {
    items: { id: string; title?: string | null }[];
  };
  const found = items.find((item) => item.title === "Report on Q3");
  if (!found) throw new Error("The seeded lead task is missing");
  return `/c/${found.id}`;
}

/** Whether a press on each corner and the middle of `target` reaches it. */
const reachable = (target: Locator) =>
  target.evaluate((element) => {
    const { left, top, right, bottom } = element.getBoundingClientRect();
    const inset = 3;
    return [
      [left + inset, top + inset],
      [right - inset, top + inset],
      [left + inset, bottom - inset],
      [right - inset, bottom - inset],
      [(left + right) / 2, (top + bottom) / 2],
    ].every(([x = 0, y = 0]) => {
      const hit = document.elementFromPoint(x, y);
      return hit !== null && (element.contains(hit) || hit.contains(element));
    });
  });

// WEB-E2E-207 (backs WEB-U-711): a scheduled full run of 22 Dec 2026. One request of an open task page was cut and
// everything after it was answered, and the page said "The server could not be reached" until the test gave up.
for (const [what, path, shows] of [
  ["a task's models", "/api/v1/models", /^Model: (?!.*unavailable)/],
  ["a task's environments", "/api/v1/templates", /^Environment: /],
] as const)
  test(`WEB-E2E-207 ${what}, cut once, come by themselves`, async ({
    page,
  }) => {
    await signIn(page);
    const cuts = await cutOnce(page, path);
    await page.goto(await lead(page));
    await expect(page.getByRole("button", { name: shows })).toBeVisible();
    await expect.poll(cuts).toBe(2);
    await expect(page.locator(".choices-failed, .choices-notice")).toHaveCount(
      0,
    );
    await expect(page.getByText(NETWORK)).toHaveCount(0);
  });

test("WEB-E2E-207 a settings list, cut once, comes by itself", async ({
  page,
}) => {
  await signIn(page);
  const cuts = await cutOnce(page, "/api/v1/admin/templates");
  await page.goto("/settings/environments");
  await expect(
    page.getByRole("table", { name: "Environments", exact: true }),
  ).toBeVisible();
  await expect(page.getByText(/could not be loaded/)).toHaveCount(0);
  expect(cuts()).toBe(2);
});

// WEB-E2E-208 (backs WEB-U-712): that message lay on top of the helpers' strip, so "All helpers" could not be pressed.
for (const [width, height] of [
  [1440, 900],
  [390, 844],
] as const)
  test(`WEB-E2E-208 a list that fails is said in a row of its own, over nothing ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    // An answer, though an error: it stays until its person tries again.
    for (const path of ["/api/v1/models", "/api/v1/templates"])
      await page.route(
        (url) => url.pathname === path,
        (route) =>
          route.fulfill({
            status: 500,
            json: { error: { code: "internal", message: "synthetic" } },
          }),
      );
    await page.goto(await lead(page));
    const strip = page.getByRole("region", { name: "Helpers" });
    await expect(strip).toBeVisible();
    const again = page.getByRole("button", { name: "Try again", exact: true });
    const reload = page.getByRole("button", { name: "Reload environments" });
    await expect(again).toBeVisible();
    await expect(reload).toBeVisible();
    await capture(page, `list-failed-${width}`);
    for (const button of [
      again,
      reload,
      ...(await strip.getByRole("button").all()),
    ])
      expect.soft(await reachable(button), await button.innerText()).toBe(true);
    const message = page.getByRole("alert").filter({ hasText: /\S/ });
    for (const words of await message.all())
      expect.soft(await reachable(words), await words.innerText()).toBe(true);
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    ).toBe(true);
    // The task stays usable: the strip opens.
    await strip.getByRole("button").last().click();
    await expect(page.getByRole("dialog")).toBeVisible();
  });

// The line a model switch earns stays until it is closed, so it stands in that row too: over the strip it hid the same
// buttons.
for (const [width, height] of [
  [1440, 900],
  [390, 844],
] as const)
  test(`WEB-E2E-208 a level that went back is said in that row, and the row goes with it ${width}`, async ({
    page,
    request,
  }) => {
    await resetFront(request, ["agent-teams", "thinking-levels"]);
    await page.setViewportSize({ width, height });
    await signIn(page);
    const task = await lead(page);
    // The seeded lead's own model isn't among this scenario's; one that offers levels is, with one chosen.
    const set = await page.request.patch(
      `/api/v1/conversations${task.slice(2)}`,
      {
        headers: { "Idempotency-Key": randomUUID() },
        data: { route: "gpt", reasoning_level: "high" },
      },
    );
    expect(set.status()).toBe(200);
    await page.goto(task);
    const header = page.getByRole("region", { name: "Task header" });
    const pick = async (picker: RegExp, option: RegExp) => {
      await header.getByRole("button", { name: picker }).click();
      await page.getByRole("menuitemradio", { name: option }).click();
    };
    const strip = page.getByRole("region", { name: "Helpers" });
    await expect(strip).toBeVisible();
    await expect(
      header.getByRole("button", { name: "Thinking: High" }),
    ).toBeVisible();
    const before = await strip.boundingBox();
    await pick(/^Model: /, /^Small/);
    const line = page.getByText(
      "Thinking is back to Low, the default for Small.",
    );
    await expect(line).toBeVisible();
    await capture(page, `level-back-${width}`);
    const close = page.getByRole("button", { name: "Close", exact: true });
    for (const target of [
      line,
      close,
      ...(await strip.getByRole("button").all()),
    ])
      expect.soft(await reachable(target), await target.innerText()).toBe(true);
    await close.click();
    await expect(line).toHaveCount(0);
    await expect(page.locator(".choices-row")).toBeHidden();
    expect((await strip.boundingBox())?.y).toBe(before?.y);
  });
