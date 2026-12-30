import { randomUUID } from "node:crypto";

import { expect, test, type Page } from "@playwright/test";

import { capture } from "./evidence";
import { afterStart, budget, scaled } from "./stack-start";
import { bootstrap } from "./ux/flow";

// WEB-E2E-283 (ADR-0039 §2, §6): a person takes over while the agent saves its screen. The scripted agent (DESK-T in
// deploy/tests/fixtures/desktop.json) saves over and over; the person takes over at another moment each time, and
// shows a page in one colour that nothing else on the desktop has. None of the pictures in the workspace may hold it.

test.skip(
  process.env.TQA_STACK_SUITE !== "desktop",
  "Requires the desktop stack suite",
);

const ROUNDS = 20;
/** The moments of the Take overs are spread over this long, which one saving and the step after it fit in. */
const SPREAD_MS = 900;
const PHRASE = "DESK-T save the screen over and over";
const FOLDER = "screenshots";
const PRIVATE_PAGE = "data:text/html,<body bgcolor=magenta>";

const screen = (page: Page) => page.getByRole("region", { name: "Screen" });
const status = (page: Page) => screen(page).getByRole("status").first();
const writing = (origin: string) => ({
  "Idempotency-Key": randomUUID(),
  Origin: origin,
});

async function say(page: Page, origin: string, id: string) {
  const sent = await page.request.post(`/api/v1/conversations/${id}/messages`, {
    headers: writing(origin),
    data: { text: `${PHRASE}.`, attachments: [] },
  });
  expect(sent.ok(), "the message is taken").toBe(true);
}

/** The names in the pictures' folder; none while there is no folder yet. */
async function saved(page: Page, id: string) {
  const listed = await page.request.get(
    `/api/v1/conversations/${id}/files?path=${FOLDER}&limit=500`,
  );
  if (!listed.ok()) return [];
  const { items } = (await listed.json()) as { items: { name: string }[] };
  return items.map(({ name }) => name).sort();
}

/** How much of the live picture is the person's page, from 0 to 1. */
function privateShare(page: Page) {
  return screen(page)
    .locator("canvas")
    .first()
    .evaluate((canvas: HTMLCanvasElement) => {
      const { width, height } = canvas;
      const pixels = canvas
        .getContext("2d", { willReadFrequently: true })
        ?.getImageData(0, 0, width, height).data;
      let count = 0;
      for (let i = 0; pixels && i < pixels.length; i += 4)
        if (pixels[i]! > 200 && pixels[i + 1]! < 60 && pixels[i + 2]! > 200)
          count += 1;
      return count / Math.max(1, width * height);
    });
}

/** Opens `address` in the desktop's browser as the person does, until the screen shows it. */
async function visit(page: Page, address: string, shown: boolean) {
  await expect(async () => {
    await screen(page)
      .getByLabel("The agent's desktop, live, you have control", {
        exact: true,
      })
      .click();
    await page.keyboard.press("Control+l");
    await page.keyboard.type(address);
    await page.keyboard.press("Enter");
    await expect
      .poll(async () => (await privateShare(page)) > 0.5, { timeout: 4_000 })
      .toBe(shown);
  }).toPass({ timeout: scaled(40_000) });
}

/** A saved picture as the browser reads it: its size and how many of its pixels are the person's page. */
async function judge(page: Page, id: string, name: string) {
  const file = await page.request.get(
    `/api/v1/conversations/${id}/files/download?path=${FOLDER}/${encodeURIComponent(name)}`,
  );
  expect(file.ok(), name).toBe(true);
  return page.evaluate(
    async (base64) => {
      const bytes = Uint8Array.from(atob(base64), (one) => one.charCodeAt(0));
      const bitmap = await createImageBitmap(new Blob([bytes]));
      const { width, height } = bitmap;
      const context = new OffscreenCanvas(width, height).getContext("2d")!;
      context.drawImage(bitmap, 0, 0);
      const { data } = context.getImageData(0, 0, width, height);
      let count = 0;
      for (let i = 0; i < data.length; i += 4)
        if (data[i]! > 200 && data[i + 1]! < 60 && data[i + 2]! > 200)
          count += 1;
      return { width, height, count };
    },
    (await file.body()).toString("base64"),
  );
}

test("WEB-E2E-283 a Take over while the agent saves its screen: no saved picture holds what the person did", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 600_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await bootstrap(page);
  const created = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title: PHRASE, model_route: "local", template: "desktop" },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  await say(page, baseURL, id);
  await page.goto(`/c/${id}`);
  await expect
    .poll(async () => (await saved(page, id)).length, {
      timeout: afterStart(120_000),
    })
    .toBeGreaterThan(0);
  if (!(await screen(page).isVisible()))
    await page.getByRole("button", { name: /^Screen/ }).click();

  const grew: number[] = [];
  for (let round = 0; round < ROUNDS; round += 1) {
    if (round > 0) {
      const before = (await saved(page, id)).length;
      await say(page, baseURL, id);
      await expect
        .poll(async () => (await saved(page, id)).length, {
          timeout: scaled(60_000),
          intervals: [50],
        })
        .toBeGreaterThan(before);
      grew.push((await saved(page, id)).length - before);
    }
    await page.waitForTimeout((round * SPREAD_MS) / ROUNDS);
    await screen(page).getByRole("button", { name: "Take over" }).click();
    await expect(status(page)).toHaveText(/^You have control\./, {
      timeout: scaled(60_000),
    });
    await visit(page, PRIVATE_PAGE, true);
    const held = await saved(page, id);
    if (round === 0) await capture(page, "take-over-while-saving");
    await page.waitForTimeout(500);
    expect(await saved(page, id), "nothing is saved in control").toEqual(held);
    await visit(page, "about:blank", false);
    await screen(page).getByRole("button", { name: "Hand back" }).click();
    await expect(status(page)).toHaveText(/^You handed back the desktop\./);
  }
  const names = await saved(page, id);
  expect(names.length).toBeGreaterThanOrEqual(ROUNDS);
  const wrong = [];
  for (const name of names) {
    expect(name).toMatch(/^\d{4}-\d{2}-\d{2}-\d{4}(-\d+)?\.png$/);
    const { width, height, count } = await judge(page, id, name);
    if (width !== 1280 || height !== 800 || count > 0)
      wrong.push({ name, width, height, count });
  }
  console.log(
    `WEB-E2E-283 ${names.length} pictures of ${ROUNDS} Take overs, ${wrong.length} wrong; new ones before each: ${grew.join(" ")}`,
  );
  expect(wrong).toEqual([]);

  // The control: with the page left open, the agent's next picture holds it, so the look above can see it.
  await screen(page).getByRole("button", { name: "Take over" }).click();
  await expect(status(page)).toHaveText(/^You have control\./, {
    timeout: scaled(60_000),
  });
  await visit(page, PRIVATE_PAGE, true);
  await screen(page).getByRole("button", { name: "Hand back" }).click();
  await expect(status(page)).toHaveText(/^You handed back the desktop\./);
  await say(page, baseURL, id);
  await expect
    .poll(async () => (await saved(page, id)).length, {
      timeout: scaled(60_000),
    })
    .toBeGreaterThan(names.length);
  const next = (await saved(page, id)).find((name) => !names.includes(name));
  const { count } = await judge(page, id, next ?? "");
  expect(count, "the control picture shows the page").toBeGreaterThan(500_000);
});
