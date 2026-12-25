import { randomUUID } from "node:crypto";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import { signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-234 (18.6.1): Take over stands still while the desktop's picture comes. The screen's first bytes are held
// back, so the panel says "Watching." with no picture yet; the buttons' places are read then and once it is drawn. A
// press that begins before the picture and ends after it is a press on Take over: before 18.6.1 the button dropped by
// the picture's height under it, and the press was lost without a word.

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["desktop"]);
});

/** Opens a Desktop's screen with its first bytes held back until `release`; the panel says "Watching." by then. */
async function heldBack(page: Page, width: number, height: number) {
  const { promise: released, resolve: release } =
    Promise.withResolvers<undefined>();
  await page.routeWebSocket(/\/screen$/, (socket) => {
    const server = socket.connectToServer();
    server.onMessage((message) => {
      // The gateway's own words pass at once; the desktop's bytes wait.
      if (typeof message === "string") socket.send(message);
      else void released.then(() => socket.send(message));
    });
  });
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
  await page.getByRole("button", { name: "Screen", exact: true }).click();
  const panel = page.getByRole("region", { name: "Screen" });
  const status = panel.getByRole("status").first();
  await expect(status).toHaveText(/^Watching\./);
  const canvas = panel.locator(".screen-picture canvas").last();
  await expect(canvas).toBeHidden();
  /** Each button under the picture, and where it stands. */
  const places = () =>
    panel.locator(".screen-actions button").evaluateAll((buttons) =>
      buttons.map((button) => {
        const { left, top } = button.getBoundingClientRect();
        return [button.textContent, Math.round(left), Math.round(top)];
      }),
    );
  const shoot = async (name: string) => {
    const directory = process.env.TQA_WEB_EVIDENCE_DIR;
    if (!directory) return;
    await mkdir(directory, { recursive: true });
    await page.screenshot({
      path: join(directory, `screen-steady-${name}-${width}.png`),
    });
  };
  return {
    panel,
    status,
    canvas,
    places,
    shoot,
    release: () => release(undefined),
  };
}

for (const [width, height] of [
  [390, 844],
  [1280, 800],
] as const)
  test(`WEB-E2E-234 nothing moves when the desktop's picture comes (${width})`, async ({
    page,
  }) => {
    const { panel, status, canvas, places, shoot, release } = await heldBack(
      page,
      width,
      height,
    );
    const takeOver = panel.getByRole("button", { name: "Take over" });
    await expect(takeOver).toBeVisible();
    const before = await places();
    await shoot("coming");
    await takeOver.hover();
    await page.mouse.down();
    release();
    await expect(canvas).toBeVisible();
    expect(await places()).toEqual(before);
    await shoot("drawn");
    await page.mouse.up();
    await expect(status).toHaveText(/^You have control\./);
  });

test("WEB-E2E-234 Expand pressed before the picture opens the same place, and the picture comes there", async ({
  page,
}) => {
  const { panel, canvas, places, shoot, release } = await heldBack(
    page,
    1280,
    800,
  );
  const coming = panel.getByText("The picture is coming…");
  const small = await coming.boundingBox();
  await panel.getByRole("button", { name: "Expand" }).click();
  await expect(panel.getByRole("button", { name: "Full width" })).toBeVisible();
  await expect(coming).toBeVisible();
  const place = await coming.boundingBox();
  expect(place?.width).toBeGreaterThan(small?.width ?? Infinity);
  const before = await places();
  await shoot("expanded-coming");
  release();
  await expect(canvas).toBeVisible();
  await expect(coming).toHaveCount(0);
  expect(await places()).toEqual(before);
  expect(await panel.locator(".screen-picture").boundingBox()).toEqual(place);
  await shoot("expanded-drawn");
});
