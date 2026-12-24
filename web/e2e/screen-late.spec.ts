import { randomUUID } from "node:crypto";

import { capture } from "./evidence";
import { HOLD } from "./front/stream.mjs";
import { settled } from "./motion";
import { signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-244 (backs WEB-U-749, 18.6.3): a Desktop's notices load after the page, and only they say that somebody holds
// the Desktop. On a slow line the message box must not say meanwhile that a waiting message goes when the agent
// finishes; nothing moves when they come; and where their code can't load, the page shows no failure in its middle.
// The person holds the Desktop in one tab and opens the task in another: a page that is reloaded gives its hold up, by
// the gateway's rule (page_closed). What waits is this test's own answer, as the fake front holds no message meanwhile.

const CODE = "**/_next/static/chunks/**";
/** Words of the layer's own, by which its code is told from the page's. */
const LAYER = "The desktop was handed back when the server restarted";

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["desktop"]);
});

/** A Desktop's new task, open in `page`. */
async function opened(page: Page, width: number, height: number) {
  await page.setViewportSize({ width, height });
  await signIn(page);
  const response = await page.request.post("/api/v1/conversations", {
    headers: { "Idempotency-Key": randomUUID() },
    data: {
      title: "Fill in the form",
      model_route: "local",
      template: "desktop",
    },
  });
  expect(response.status()).toBe(201);
  const { id } = (await response.json()) as { id: string };
  await page.goto(`/c/${encodeURIComponent(id)}`);
  return page.locator(".composer-input");
}

/** A Desktop's task, held in the first tab; its second tab isn't open yet. */
async function held(page: Page, width: number, height: number) {
  const box = await opened(page, width, height);
  await box.fill("Summarize the workspace.");
  await box.press("Enter");
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/);
  await page.getByRole("button", { name: "Screen", exact: true }).click();
  const panel = page.getByRole("region", { name: "Screen" });
  await panel.getByRole("button", { name: "Take over" }).click();
  await expect(panel.getByRole("status").first()).toHaveText(
    /^You have control\./,
  );
  const me = (await (await page.request.get("/api/v1/auth/me")).json()) as {
    id: string;
    email: string;
  };
  const second = await page.context().newPage();
  await second.setViewportSize({ width, height });
  await second.route(/\/messages\/queued$/, (route) =>
    route.fulfill({
      json: {
        items: [
          {
            id: "900",
            text: "I’ve signed in; carry on.",
            attachments: [],
            author: { id: me.id, email: me.email },
            created_at: new Date().toISOString(),
            state: "held",
          },
        ],
      },
    }),
  );
  return { second, address: page.url() };
}

/** Holds back the layer's code in `page` until `release`; `waits` counts what asked for it. */
async function late(page: Page) {
  const { promise: released, resolve } = Promise.withResolvers<undefined>();
  let count = 0;
  await page.route(CODE, async (route) => {
    const response = await route.fetch();
    if ((await response.text()).includes(LAYER)) {
      count += 1;
      await released;
    }
    await route.fulfill({ response });
  });
  return { waits: () => count, release: () => resolve(undefined) };
}

const block = (page: Page) =>
  page.getByRole("region", { name: "Waiting to send" });
/** Where the message box, what waits over it, and the task's turn stand. */
const places = (page: Page) =>
  page
    .locator(".waiting-block, .composer-input, .user-message")
    .evaluateAll((parts) =>
      parts.map((each) => {
        const { left, top, width, height } = each.getBoundingClientRect();
        return [left, top, width, height].map(Math.round);
      }),
    );

for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const) {
  test(`WEB-E2E-244 the message box says nothing wrong until the desktop's notices are there (${width})`, async ({
    page,
  }) => {
    const { second, address } = await held(page, width, height);
    const { waits, release } = await late(second);
    await second.goto(address);
    await expect(block(second)).toBeVisible();
    await expect.poll(waits).toBeGreaterThan(0);
    await settled(second);
    await capture(second, `screen-late-before-${width}`);
    await expect(
      block(second)
        .getByText(/when it finishes/)
        .filter({ visible: true }),
    ).toHaveCount(0);
    const before = await places(second);
    release();
    await expect(
      block(second).getByText(/when you hand back the desktop/),
    ).toBeVisible();
    await expect(second.getByText("You took over the desktop.")).toBeVisible();
    await settled(second);
    await capture(second, `screen-late-after-${width}`);
    expect(await places(second)).toEqual(before);
  });

  test(`WEB-E2E-244 no failure stands in the page while the notices' code can't load (${width})`, async ({
    page,
  }) => {
    const { second, address } = await held(page, width, height);
    let drops = 0;
    let down = true;
    await second.route(CODE, async (route) => {
      const response = await route.fetch();
      if (down && (await response.text()).includes(LAYER)) {
        drops += 1;
        await route.abort();
      } else await route.fulfill({ response });
    });
    await second.goto(address);
    await expect(block(second)).toBeVisible();
    // The page asks a few times before it gives up; then the answer shows with plain words for its steps (WEB-U-422).
    await expect(
      second.getByText(/^The workspace contains a Rust project/),
    ).toBeVisible({ timeout: 20_000 });
    expect(drops).toBeGreaterThan(0);
    await second.waitForTimeout(1_000);
    await capture(second, `screen-late-failed-${width}`);
    await expect(
      second.getByText("This panel could not be displayed."),
    ).toHaveCount(0);
    down = false;
    await expect(
      block(second).getByText(/when you hand back the desktop/),
    ).toBeVisible({ timeout: 20_000 });
  });

  // Where nobody holds the Desktop the sentence may be a line shorter than the room kept for it, so the block's top may
  // come down by that line. The button beside it must stay under a pointer that is on its way to it.
  test(`WEB-E2E-244 Stop and send now stays in reach when nobody holds the desktop (${width})`, async ({
    page,
  }) => {
    const box = await opened(page, width, height);
    await box.fill(HOLD);
    await box.press("Enter");
    await expect(page.getByText("I’ll check the project files.")).toBeVisible();
    await box.fill("Also update the README.");
    await box.press("Enter");
    await expect(block(page)).toBeVisible();
    const { waits, release } = await late(page);
    await page.reload();
    const stop = block(page).getByRole("button", { name: "Stop and send now" });
    await expect(stop).toBeVisible();
    await expect.poll(waits).toBeGreaterThan(0);
    await settled(page);
    await capture(page, `screen-late-free-before-${width}`);
    const before = await stop.boundingBox();
    release();
    await expect(page.getByText("I’ll check the project files.")).toBeVisible();
    await expect(block(page).getByText(/when it finishes/)).toBeVisible();
    await settled(page);
    await capture(page, `screen-late-free-after-${width}`);
    const after = await stop.boundingBox();
    if (!before || !after) throw new Error("The button has no place");
    const moved = Math.abs(after.y - before.y);
    console.log(
      `Stop and send now moved ${moved} of ${before.height} px at ${width}`,
    );
    expect(moved).toBeLessThanOrEqual(before.height / 2);
    expect(Math.abs(after.x - before.x)).toBeLessThanOrEqual(1);
  });
}
