import { randomUUID } from "node:crypto";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type BrowserContext, type Page } from "@playwright/test";

import { openCard } from "./cards";
import { chooseEnvironment } from "./environment";
import { afterStart, budget, scaled } from "./stack-start";
import { bootstrap } from "./ux/flow";

// The Desktop environment end to end on the real stack (ADR-0039; WEB-E2E-071..077), on the desktop suite's stack:
// the Desktop built-in is the image under test, and the scripted model (deploy/tests/fixtures/desktop.json) answers
// each case's DESK- phrase. Its desktop actions are keys, typing, waits and `observe` only (a click needs a ref the
// script can't know). The fake front's screen.spec.ts (WEB-E2E-037) covers the panel's every state; this suite covers
// what only a real desktop, gateway and runtime give: a live screen, Take over's stop and control, stored pictures, a
// restart, the browser's sign-out, the per-run caps and the desktop slots.
/** WEB-E2E-077's idle limit: short, so the first Desktop idles out within the test. */
const IDLE_SECONDS = 20;

test.skip(
  process.env.TQA_STACK_SUITE !== "desktop",
  "Requires the desktop stack suite",
);
// One sign-in for the whole file, its cookies reused by each test's own browser context, as the c15 stack specs do:
// each test gets a fresh context, so without them every case met the sign-in page (WEB-E2E-071 timed out on it, 12 Oct
// 2026), and a sign-in per test would pass the gateway's 10 a minute from an address (auth/rate.rs).
let session: Awaited<ReturnType<BrowserContext["storageState"]>>;
test.beforeAll(async ({ browser, baseURL }) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const context = await browser.newContext({ baseURL });
  try {
    await bootstrap(await context.newPage());
    session = await context.storageState();
  } finally {
    await context.close();
  }
});
test.beforeEach(async ({ page }) => {
  expect(session, "beforeAll's sign-in, reused by every test").toBeDefined();
  await page.context().addCookies(session.cookies);
});

const writing = (baseURL: string) => ({
  "Idempotency-Key": randomUUID(),
  Origin: baseURL,
});

// Each test's tasks go with it: deleting a task stops its environment, so its Desktop no longer counts against
// `desktop.max_sessions` (2 by default) and the next test starts one at once, whatever ran before it. Every task of
// the suite's one account is this suite's (the stack is its own).
test.afterEach(async ({ page, baseURL }) => {
  if (!baseURL) return;
  const listed = await page.request.get("/api/v1/conversations?limit=100");
  expect(listed.ok()).toBe(true);
  const { items } = (await listed.json()) as { items: { id: string }[] };
  for (const { id } of items) {
    const deleted = await page.request.delete(`/api/v1/conversations/${id}`, {
      headers: writing(baseURL),
    });
    expect(deleted.status(), `delete task ${id}`).toBe(204);
  }
});

/** A new task on `template` whose first message holds `phrase`, sent by the API; returns its id. */
async function task(
  page: Page,
  baseURL: string,
  phrase: string,
  template = "desktop",
) {
  const created = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title: phrase, model_route: "local", template },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  const sent = await page.request.post(`/api/v1/conversations/${id}/messages`, {
    headers: writing(baseURL),
    data: { text: `${phrase}.`, attachments: [] },
  });
  expect(sent.ok()).toBe(true);
  return id;
}

/** Sets an administrator's limit and returns how to put it back (a reset names the version it read). */
async function limit(page: Page, baseURL: string, key: string, value: number) {
  const listed = await page.request.get("/api/v1/admin/limits");
  expect(listed.ok()).toBe(true);
  const found = (
    (await listed.json()) as { items: { key: string; version: number }[] }
  ).items.find((item) => item.key === key);
  if (!found) throw new Error(`The gateway lists no ${key}`);
  const set = await page.request.put(`/api/v1/admin/limits/${key}`, {
    headers: writing(baseURL),
    data: { value, version: found.version },
  });
  expect(set.ok(), `set ${key} to ${value}`).toBe(true);
  const { version } = (await set.json()) as { version: number };
  return async () => {
    const reset = await page.request.delete(
      `/api/v1/admin/limits/${key}?version=${version}`,
      { headers: writing(baseURL) },
    );
    expect(reset.ok(), `reset ${key}`).toBe(true);
  };
}

/** Asks the driver to restart the gateway (demo_agents.Restarter, started for this suite) and waits until it has. */
async function restartGateway(reason: string) {
  const markers = process.env.TQA_DESKTOP_MARKERS ?? "";
  if (!markers) throw new Error("The driver must supply TQA_DESKTOP_MARKERS");
  await rm(join(markers, "restarted"), { force: true });
  await writeFile(join(markers, "restart-wanted"), reason);
  const bound = scaled(240_000);
  const started = Date.now();
  for (;;) {
    const failed = await readFile(
      join(markers, "restart-failed"),
      "utf8",
    ).catch(() => null);
    if (failed !== null)
      throw new Error(`The driver's restart failed: ${failed}`);
    if (await readFile(join(markers, "restarted"), "utf8").catch(() => null))
      return;
    if (Date.now() - started > bound)
      throw new Error(`No restart after ${bound / 1000} s`);
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

/**
 * Asks the driver to check this task's pictures on disk now, while the task exists (demo_desktop.PictureWatch; the
 * afterEach deletes every task, and its pictures with it), and waits for its verdict: a copy takes a second or two.
 */
async function picturesChecked(id: string) {
  const markers = process.env.TQA_DESKTOP_MARKERS ?? "";
  if (!markers) throw new Error("The driver must supply TQA_DESKTOP_MARKERS");
  await rm(join(markers, "pictures-checked"), { force: true });
  await rm(join(markers, "pictures-failed"), { force: true });
  // Whole or not at all: the driver reads it as soon as it exists.
  await writeFile(join(markers, "pictures-wanted.partial"), id);
  await rename(
    join(markers, "pictures-wanted.partial"),
    join(markers, "pictures-wanted"),
  );
  const bound = scaled(30_000);
  const started = Date.now();
  for (;;) {
    const failed = await readFile(
      join(markers, "pictures-failed"),
      "utf8",
    ).catch(() => null);
    if (failed !== null)
      throw new Error(
        `The driver's check of task ${id}'s pictures failed: ${failed}`,
      );
    if (
      await readFile(join(markers, "pictures-checked"), "utf8").catch(
        () => null,
      )
    )
      return;
    if (Date.now() - started > bound)
      throw new Error(
        `The driver didn't check task ${id}'s pictures within ${bound / 1000} s (demo_desktop.PictureWatch, started by demo.py --suite desktop)`,
      );
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

const panel = (page: Page) => page.getByRole("region", { name: "Screen" });
const status = (page: Page) => panel(page).getByRole("status").first();
const CONTROL = /^You have control\./;

/**
 * Opens the task's Screen panel from its toggle, unless it is open, and waits for the screen to say who holds it:
 * watching, or, after a hand-back, that the desktop was handed back (WEB-U-242: the page says so after a reload too).
 */
async function openScreen(page: Page) {
  if (!(await panel(page).isVisible()))
    await page.getByRole("button", { name: /^Screen/ }).click();
  await expect(status(page)).toHaveText(
    /^(Watching\.|You handed back the desktop\.)/,
    { timeout: afterStart(120_000) },
  );
}

/**
 * The Live picture's mean brightness (0 black to 255 white) over the whole frame, read from its canvas as the page
 * draws it, with the frame's size and its mean opacity: an empty canvas reads as size 0, and a sized one the screen
 * client hasn't drawn yet reads as opacity 0 (its pixels are transparent, so their brightness also reads 0).
 */
async function liveBrightness(page: Page) {
  return panel(page)
    .locator("canvas")
    .first()
    .evaluate((canvas: HTMLCanvasElement) => {
      const context = canvas.getContext("2d", { willReadFrequently: true });
      if (!context || canvas.width === 0 || canvas.height === 0)
        return {
          width: canvas.width,
          height: canvas.height,
          mean: 0,
          alpha: 0,
        };
      const pixels = context.getImageData(
        0,
        0,
        canvas.width,
        canvas.height,
      ).data;
      let sum = 0;
      let opaque = 0;
      for (let i = 0; i < pixels.length; i += 4) {
        sum += (pixels[i] ?? 0) + (pixels[i + 1] ?? 0) + (pixels[i + 2] ?? 0);
        opaque += pixels[i + 3] ?? 0;
      }
      return {
        width: canvas.width,
        height: canvas.height,
        mean: Math.round(sum / (pixels.length / 4) / 3),
        alpha: Math.round(opaque / (pixels.length / 4)),
      };
    });
}

/**
 * Brighter than this isn't the black frame: the one real-world use met before 17.0 read about 0, and the desktop's
 * white or a page reads far above. Low on purpose: a browser with a dark toolbar, or a busy page, can read well under
 * 200 without being black.
 */
const NOT_BLACK = 60;

/**
 * Takes over and waits for control, on time or late (a late grant says to wait, then changes). `atGrant` runs the
 * moment control is granted, before anything else is awaited.
 */
async function takeOver(page: Page, atGrant?: () => Promise<void>) {
  await panel(page).getByRole("button", { name: "Take over" }).click();
  await expect(status(page)).toHaveText(CONTROL, {
    timeout: afterStart(60_000),
  });
  if (atGrant) await atGrant();
  await expect(status(page)).toHaveText(
    "You have control. When you're done, hand back, then send a message to let the agent carry on.",
    { timeout: scaled(30_000) },
  );
}

const HANDED_BACK =
  "You handed back the desktop. Send a message to let the agent carry on.";

// WEB-U-241/243/246/247/282, and the toggle: Desktop chosen on New task, the agent's desktop
// actions with the panel opening by itself, the toggle saying the agent is on the desktop, each action's line in words,
// its pictures stored and shown, and Replay.
test("WEB-E2E-071 a Desktop task: the live screen, its step lines and pictures, and Replay", async ({
  page,
}) => {
  test.setTimeout(budget(2, 360_000));
  await page.goto("/");
  await chooseEnvironment(page, "Desktop");
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("DESK-A look at a page.");
  await input.press("Enter");
  await expect(page).toHaveURL(/\/c\/([0-9a-f-]{36})$/);
  const id = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  // The 8-second wait keeps a desktop action running: the toggle says so, and the panel has opened by itself.
  await expect(
    page.getByRole("button", {
      name: "Screen: the agent is using the desktop",
    }),
  ).toBeVisible({ timeout: afterStart(180_000) });
  await expect(panel(page)).toBeVisible();
  await expect(status(page)).toHaveText("Watching. The agent is working.");
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
    timeout: afterStart(120_000),
  });
  await expect(status(page)).toHaveText(/^Watching\.$/);
  await expect(
    page.getByRole("button", { name: "Screen", exact: true }),
  ).toBeVisible();
  // The step's lines in words: never the tool's name, the text typed, or coordinates.
  const step = page.getByRole("group", { name: "Activity" }).last();
  const toggle = step.getByRole("button", { name: /Worked for/ });
  if ((await toggle.getAttribute("aria-expanded")) !== "true")
    await toggle.click();
  for (const line of [
    "Pressed ctrl+l",
    "Typed 27 characters",
    "Pressed Return",
    /^Waited 8/,
    "Looked at the screen",
  ])
    await expect(step.getByText(line).first()).toBeVisible();
  await expect(step).not.toContainText("file:///workspace/page.html");
  // A key's card: its pictures first, before and after.
  await openCard(step.getByRole("button", { name: /Pressed Return/ }));
  await expect(step.getByText("Before", { exact: true }).first()).toBeVisible();
  await expect(step.getByText("After", { exact: true }).first()).toBeVisible();
  // Replay: the run's desktop steps, one picture at a time.
  await panel(page).getByRole("button", { name: "Replay" }).click();
  await expect(panel(page)).toContainText(/Step \d+ of \d+ · /);
  await expect(
    panel(page).getByRole("button", { name: "Previous step" }),
  ).toBeVisible();
  await expect(
    panel(page).getByRole("button", { name: "Next step" }),
  ).toBeVisible();
  // The driver checks the pictures on disk now, before the afterEach deletes the task, and its verdict names the task
  // looked at (demo_desktop.verify_result).
  const result = process.env.TQA_STACK_RESULT;
  if (!result) throw new Error("The driver must supply TQA_STACK_RESULT");
  await writeFile(result, JSON.stringify({ lookedAt: id }));
  await picturesChecked(id);
});

// WEB-U-242/270/306: Take over stops the held run, control's lines, the expanded screen with its controls and the
// desktop's Escape, Hand back and its line after a reload, then a message held during a second
// Take over that goes at the hand-back.
test("WEB-E2E-072 Take over and Hand back: control, Expand, the keyboard, a reload and a held message", async ({
  page,
  baseURL,
}, testInfo) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(2, 360_000));
  const id = await task(page, baseURL, "DESK-B hold for a take over");
  await page.goto(`/c/${encodeURIComponent(id)}`);
  await expect(page.getByLabel("Run status")).toHaveText(/^Working/, {
    timeout: afterStart(120_000),
  });
  await openScreen(page);
  await expect(
    panel(page).getByText(
      "Taking over stops the agent. After you hand back, send a message to let it carry on.",
    ),
  ).toBeVisible();
  // SBX-C-024 (real-world use before 17.0): the desktop's browser restarts at the grant, and the Live picture is never
  // black meanwhile: at the grant, then 1 s and 2 s after it. One sample each, so a shorter black gap passes unseen.
  // The picture must have its first frame before Take over: the panel says "Watching." from the gateway's first
  // control message, before the screen client's own handshake and first frame (about 100 ms more), and a grant that
  // came first was sampled on the undrawn canvas, whose transparent pixels read 0 like black (the 18.4.0 integration,
  // 6 Dec 2026: 7 of 30 runs of these steps; a person sees the panel's own surface then, WEB-U-477, never black).
  await expect
    .poll(async () => (await liveBrightness(page)).alpha, {
      message: "the Live picture's first frame before Take over",
      timeout: scaled(30_000),
    })
    .toBe(255);
  const seen: {
    at: number;
    width: number;
    height: number;
    mean: number;
    alpha: number;
  }[] = [];
  await takeOver(page, async () => {
    const granted = Date.now();
    for (const at of [0, 1, 2]) {
      await page.waitForTimeout(Math.max(0, granted + at * 1_000 - Date.now()));
      seen.push({ at, ...(await liveBrightness(page)) });
    }
  });
  // The samples as evidence, kept with the run whether it passes or fails.
  await testInfo.attach("live-brightness-at-grant.json", {
    body: JSON.stringify(seen, null, 2),
    contentType: "application/json",
  });
  console.log(
    `WEB-E2E-072 Live brightness at the grant: ${JSON.stringify(seen)}`,
  );
  for (const sample of seen) {
    expect(
      sample.width > 0 && sample.height > 0,
      `the Live picture has a frame ${sample.at} s after the grant (${JSON.stringify(sample)})`,
    ).toBe(true);
    expect(
      sample.mean,
      `the Live picture isn't black ${sample.at} s after the grant (${JSON.stringify(seen)})`,
    ).toBeGreaterThan(NOT_BLACK);
  }
  await expect(page.getByLabel("Run status")).toHaveText(/^Stopped/, {
    timeout: scaled(30_000),
  });
  await expect(
    panel(page).getByText(
      "Keys go to the desktop while it has focus; press Escape twice to give the keyboard back to the page. Nothing is copied between your computer and the desktop.",
    ),
  ).toBeVisible();
  await expect(
    panel(page).getByText(
      "A sign-in here lasts while this desktop keeps running, until someone clears its sign-ins.",
    ),
  ).toBeVisible();
  // Expand opens the screen as a file opens, a split beside the chat and never a dialog (WEB-U-565), with the status
  // and the controls; one Escape is the desktop's, twice gives the keyboard back, and then one more steps back to the
  // panel.
  await panel(page).getByRole("button", { name: "Expand" }).click();
  await expect(page.getByRole("dialog")).toHaveCount(0);
  const wide = panel(page).getByRole("button", { name: "Full width" });
  await expect(wide).toBeVisible();
  await expect(panel(page).getByRole("status").first()).toHaveText(CONTROL);
  await expect(
    panel(page).getByRole("button", { name: "Hand back" }),
  ).toBeVisible();
  await panel(page)
    // By its name: an image while watching, an application in control (the c16 a11y pass), whichever this tree has.
    .getByLabel("The agent's desktop, live, you have control", { exact: true })
    .click();
  await page.keyboard.press("Escape");
  await expect(wide).toBeVisible();
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(wide).toBeHidden();
  await expect(
    panel(page).getByRole("button", { name: "Expand" }),
  ).toBeFocused();
  // Hand back resumes nothing, and the page still says so after a reload.
  await panel(page).getByRole("button", { name: "Hand back" }).click();
  await expect(status(page)).toHaveText(HANDED_BACK);
  await expect(
    panel(page).getByRole("button", { name: "Take over" }),
  ).toBeFocused();
  await page.reload();
  await openScreen(page);
  await expect(status(page)).toHaveText(HANDED_BACK);
  // A message sent during a second Take over waits for the hand-back, then goes.
  await takeOver(page);
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("I signed in; carry on.");
  await input.press("Enter");
  // The waiting block says once that it goes at the hand-back (design note waiting-messages, 18.6.0).
  const block = page.getByRole("region", { name: "Waiting to send" });
  await expect(block).toContainText(
    "goes as one message when you hand back the desktop",
  );
  await expect(
    block.getByRole("listitem").filter({ hasText: "I signed in; carry on." }),
  ).toBeVisible();
  await panel(page).getByRole("button", { name: "Hand back" }).click();
  await expect(page.getByText("Carried on after the hand-back.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await expect(
    page.getByText("You took over the desktop.").first(),
  ).toBeVisible();
  await expect(
    page.getByText(/^You handed back the desktop after /).first(),
  ).toBeVisible();
});

// WEB-U-279: a gateway restart during Take over hands the desktop back, and the transcript says why, with no time.
test("WEB-E2E-073 a gateway restart during Take over hands the desktop back, and says so", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(3, 480_000));
  const id = await task(page, baseURL, "DESK-C hold for a restart");
  await page.goto(`/c/${encodeURIComponent(id)}`);
  await openScreen(page);
  await takeOver(page);
  await restartGateway("WEB-E2E-073: a restart during Take over");
  await expect(
    page.getByText("The desktop was handed back when the server restarted."),
  ).toBeVisible({ timeout: afterStart(120_000) });
  await expect(status(page)).toHaveText(/^Watching\.$/, {
    timeout: afterStart(120_000),
  });
});

// WEB-U-244/259: Clear the browser's sign-ins: unavailable while the agent works; after a Take over and
// Hand back, asked, then cleared by the desktop, said in the panel and the transcript.
test("WEB-E2E-074 Clear the browser's sign-ins after a Take over, not while the agent works", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(2, 360_000));
  const id = await task(page, baseURL, "DESK-D hold before clearing");
  await page.goto(`/c/${encodeURIComponent(id)}`);
  await openScreen(page);
  await panel(page)
    .getByRole("button", { name: "More actions for the screen" })
    .click();
  const item = page.getByRole("menuitem", {
    name: /Clear the browser's sign-ins/,
  });
  await expect(item).toHaveAttribute("aria-disabled", "true");
  await expect(item).toHaveAccessibleDescription(
    /Available when the agent isn't working\./,
  );
  await page.keyboard.press("Escape");
  await takeOver(page);
  await panel(page).getByRole("button", { name: "Hand back" }).click();
  await expect(status(page)).toHaveText(HANDED_BACK);
  await panel(page)
    .getByRole("button", { name: "More actions for the screen" })
    .click();
  await page
    .getByRole("menuitem", { name: "Clear the browser's sign-ins" })
    .click();
  const dialog = page.getByRole("dialog", {
    name: "Clear the desktop browser's sign-ins?",
  });
  await dialog.getByRole("button", { name: "Clear sign-ins" }).click();
  await expect(
    panel(page).getByText("The desktop browser's sign-ins were cleared."),
  ).toBeVisible({ timeout: afterStart(60_000) });
  await expect(
    page
      .getByRole("region", { name: "Transcript" })
      .getByText("The desktop browser's sign-ins were cleared."),
  ).toBeVisible();
});

// WEB-U-241, GW-I-228: the per-run cap on desktop actions, at 1: the second action is refused and its line says
// so in words; the run carries on.
test("WEB-E2E-075 a run past its desktop actions cap is told so, in words", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(2, 300_000));
  const reset = await limit(page, baseURL, "computer.max_actions_per_run", 1);
  try {
    const id = await task(page, baseURL, "DESK-E two desktop actions");
    await page.goto(`/c/${encodeURIComponent(id)}`);
    await expect(page.getByText("Stopped at the limit.")).toBeVisible({
      timeout: afterStart(180_000),
    });
    const step = page.getByRole("group", { name: "Activity" }).last();
    const toggle = step.getByRole("button", { name: /Worked for/ });
    if ((await toggle.getAttribute("aria-expanded")) !== "true")
      await toggle.click();
    await expect(
      step.getByText(
        "No more desktop actions this run: the action limit was reached",
      ),
    ).toBeVisible();
  } finally {
    await reset();
  }
});

// #13/#31 (WEB-U-001; ADR-0039 §10, amended 12 Oct 2026): with one Desktop at once, a second desktop task waits for
// it and says so; stopping the first's run doesn't free it (an idle Desktop is never retired for a waiter: its
// browser's sign-ins would go), and the second starts once the first idles out, here after a short idle limit.
test("WEB-E2E-077 a desktop task waits for a free desktop, says so, and starts when one idles out", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(3, 480_000));
  // Set before the first task starts: a sandbox keeps the idle limit it started with.
  const idle = await limit(page, baseURL, "sandbox.idle_seconds", IDLE_SECONDS);
  const reset = await limit(page, baseURL, "desktop.max_sessions", 1);
  try {
    const first = await task(page, baseURL, "DESK-G hold a desktop first");
    await page.goto(`/c/${encodeURIComponent(first)}`);
    await expect(page.getByLabel("Run status")).toHaveText(/^Working/, {
      timeout: afterStart(180_000),
    });
    const second = await task(page, baseURL, "DESK-G hold a desktop second");
    await page.goto(`/c/${encodeURIComponent(second)}`);
    await expect(page.getByLabel("Run status")).toHaveText(
      "Waiting for a free desktop: other tasks are using them all. One frees soon after another task finishes.",
      { timeout: afterStart(60_000) },
    );
    await page.goto(`/c/${encodeURIComponent(first)}`);
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    await expect(page.getByLabel("Run status")).toHaveText(/^Stopped/, {
      timeout: scaled(60_000),
    });
    // Stopped, the first Desktop is idle but still up: the second still waits.
    await page.goto(`/c/${encodeURIComponent(second)}`);
    await expect(page.getByLabel("Run status")).toHaveText(
      /^Waiting for a free desktop/,
    );
    // Once the first has been idle for its limit its sandbox ends, and the second starts.
    await expect(page.getByLabel("Run status")).toHaveText(/^Working/, {
      timeout: afterStart(180_000 + IDLE_SECONDS * 1000),
    });
    await page.getByRole("button", { name: "Stop", exact: true }).click();
  } finally {
    await reset();
    await idle();
  }
});

// A first-hour check before 17.0: a Desktop task's transcript filled with
// "The agent couldn't reach accounts.google.com …" and the like, the desktop browser's own background calls, before
// the model answered anything. The browser now makes none (images/runtime: the managed policy and the switches file),
// so a fresh Desktop's first minute, its browser up and idle, adds no such notice on a stack whose allow-list is empty.
test("WEB-E2E-082 a fresh Desktop's first minute adds no blocked-network notice", async ({
  page,
}) => {
  test.setTimeout(budget(2, 300_000));
  await page.goto("/");
  await chooseEnvironment(page, "Desktop");
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("DESK-H a quiet first minute.");
  await input.press("Enter");
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
    timeout: afterStart(180_000),
  });
  // The desktop is up and its browser running.
  await openScreen(page);
  const started = Date.now();
  const blocked = page.getByText(/^The agent couldn't reach /);
  while (Date.now() - started < scaled(60_000)) {
    await expect(blocked).toHaveCount(0);
    await page.waitForTimeout(5_000);
  }
  // And after a reload, from the stored history.
  await page.reload();
  await expect(page.getByText("Ready.", { exact: true })).toBeVisible();
  await expect(blocked).toHaveCount(0);
});

/** A task's journal, as the gateway serves it: each item's event type, run and what a tool's result said. */
type Journal = {
  event?: { type: string; run_id?: string; content?: unknown };
}[];

async function journal(page: Page, id: string): Promise<Journal> {
  const response = await page.request.get(
    `/api/v1/conversations/${id}/events?limit=1000`,
  );
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { items: Journal }).items;
}

/** How many events of `type` the task's journal holds. */
async function counted(page: Page, id: string, type: string) {
  return (await journal(page, id)).filter((item) => item.event?.type === type)
    .length;
}

// WEB-E2E-159 (RT-I-071, TOOL-U-165): a Desktop task of the Product Owner's, 12 Dec 2026. To keep a sign-in, its agent
// stopped the desktop's browser and started its own on the desktop's profile; every launch of the desktop's browser
// was then handed to the agent's and waited out its 15 s bound, so each message showed "Sending…" 15 s, and Send now
// took 30 s (the stopped run's end, then the next run's start). The task keeps its sign-in, as the owner's did, so a
// run's end checks the browser rather than emptying the profile. The settle after the first run lets that run's end
// finish whichever way it goes: each delay measured after it is the next run's own.
test("WEB-E2E-159 an agent's own browser on the desktop's profile holds up no message, nor Send now", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(1, 420_000));
  const created = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title: "DESK-I", model_route: "local", template: "desktop" },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  const kept = await page.request.patch(`/api/v1/conversations/${id}`, {
    headers: writing(baseURL),
    data: { keep_sign_in: true },
  });
  expect(kept.ok(), "Keep the sign-in for this task").toBe(true);
  const send = async (text: string) => {
    const sent = await page.request.post(
      `/api/v1/conversations/${id}/messages`,
      { headers: writing(baseURL), data: { text, attachments: [] } },
    );
    expect(sent.ok(), `send ${text}`).toBe(true);
  };
  /** Waits for the task's `n`th message to reach the agent; answers how long it took from `since`. */
  const reached = async (n: number, since: number) => {
    await expect
      .poll(() => counted(page, id, "message.user"), {
        timeout: scaled(120_000),
        intervals: [200],
      })
      .toBe(n);
    return Date.now() - since;
  };
  const measured = (what: string, ms: number) => {
    test
      .info()
      .annotations.push({ type: "measure", description: `${what}: ${ms} ms` });
    console.log(`MEASURE WEB-E2E-159 ${what}: ${ms} ms after it was sent`);
    // Before the fix: at least 15 s (the launch's bound), 30 s after Send now. A run's start with the desktop's own
    // browser up takes about a second.
    expect.soft(ms, `${what}: no wait for a browser`).toBeLessThan(10_000);
  };

  await send("DESK-I an agent's own browser.");
  await expect
    .poll(() => counted(page, id, "run.completed"), {
      timeout: afterStart(180_000),
    })
    .toBe(1);
  expect(
    JSON.stringify(await journal(page, id)),
    "the agent's own browser answered on its port",
  ).toContain("own browser: 200");
  await page.waitForTimeout(25_000);

  let since = Date.now();
  await send("Hold on.");
  measured("the next message", await reached(2, since));

  // The held run: a message sent meanwhile waits, and Send now stops the run and sends it.
  // Its run is recorded after the message itself, in a step of its own: a single look right after the message may be early.
  let runs: string[] = [];
  await expect
    .poll(async () => {
      runs = (await journal(page, id)).flatMap((item) =>
        item.event?.type === "run.started" ? [item.event.run_id ?? ""] : [],
      );
      return runs.length;
    })
    .toBe(2);
  const held = runs.at(-1) ?? "";
  await send("Check the browsers.");
  await expect
    .poll(async () => {
      const queued = await page.request.get(
        `/api/v1/conversations/${id}/messages/queued`,
      );
      expect(queued.ok()).toBe(true);
      const { items } = (await queued.json()) as { items: { state: string }[] };
      return items.map((item) => item.state);
    })
    .toContain("held");
  since = Date.now();
  const now = await page.request.post(
    `/api/v1/conversations/${id}/runs/${held}/send-now`,
    { headers: writing(baseURL), data: {} },
  );
  expect(now.ok(), "Send now").toBe(true);
  measured("the message sent now", await reached(3, since));

  // The agent's own browser is gone and the desktop's own is back, so Take over and the screen find it.
  await expect
    .poll(() => counted(page, id, "run.completed"), {
      timeout: scaled(120_000),
    })
    .toBe(2);
  const checked = JSON.stringify(
    (await journal(page, id))
      .filter((item) => item.event?.type === "tool.result")
      .at(-1),
  );
  expect(checked).toContain("own browser: stopped");
  expect(checked).toContain("desktop browser: running");
});

/** A workspace file's text, or null while it doesn't exist. */
async function fileText(page: Page, id: string, path: string) {
  const response = await page.request.get(
    `/api/v1/conversations/${id}/files/content?path=${encodeURIComponent(path)}`,
  );
  if (!response.ok()) return null;
  return (
    ((await response.json()) as { text: string | null }).text?.trim() ?? null
  );
}

// WEB-E2E-160 (ADR-0042): a watcher wakes its own task. The Product Owner's Desktop task of 12 Dec 2026 couldn't stay
// awake for a web chat: a watcher its agent started in the background was stopped when its command returned, and
// nothing in the sandbox could wake the task. The scripted agent (DESK-W) starts one watcher as agents do today
// (`nohup … &`), which the runtime stops by design, and one with `tqa-watch`, which must keep running and turn each new
// chat file into a wake. A chat message is an upload `uploads/chat-<n>.txt`, as the stand-in for a page's new message.
test("WEB-E2E-160 a watcher started with tqa-watch keeps running and wakes its task", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(1, 300_000));
  const id = await task(page, baseURL, "DESK-W a watcher wakes its task");
  await expect
    .poll(() => counted(page, id, "run.completed"), {
      timeout: afterStart(180_000),
    })
    .toBe(1);
  const said = JSON.stringify(await journal(page, id));
  expect(said, "the plain watcher ran while its command did").toMatch(
    /plain watcher beat: \d+/,
  );
  // The plain background watcher is gone once its command returned (by design: ADR-0039 section 10's reaper).
  const plain = await fileText(page, id, "plain-beat");
  await page.waitForTimeout(4_000);
  expect(
    await fileText(page, id, "plain-beat"),
    "the plain watcher stopped",
  ).toBe(plain);
  console.log(
    `MEASURE WEB-E2E-160 the plain watcher's last beat: ${plain}, 4 s later: unchanged`,
  );

  expect(said, "tqa-watch started the watcher").toContain("tqa-watch exit: 0");
  // The watcher started with tqa-watch keeps beating after its command and the run ended.
  const first = await fileText(page, id, "watch-beat");
  expect(first, "the watcher wrote its beat").not.toBeNull();
  await page.waitForTimeout(5_000);
  expect(
    await fileText(page, id, "watch-beat"),
    "the watcher still runs",
  ).not.toBe(first);

  // A new chat message wakes the task with the watcher's line, within 8 s (the watcher polls every 2 s).
  const since = Date.now();
  const uploaded = await page.request.post(
    `/api/v1/conversations/${id}/uploads?name=chat-1.txt`,
    {
      headers: { Origin: baseURL, "content-type": "application/octet-stream" },
      data: Buffer.from("Anna: is the shop open today?"),
    },
  );
  expect(uploaded.status()).toBe(201);
  await expect
    .poll(() => counted(page, id, "message.user"), {
      timeout: scaled(30_000),
      intervals: [200],
    })
    .toBe(2);
  const woke = Date.now() - since;
  console.log(
    `MEASURE WEB-E2E-160 the chat message woke the task ${woke} ms after it arrived`,
  );
  expect.soft(woke, "woken within 8 s").toBeLessThan(8_000);
  const wake = (await journal(page, id))
    .filter((item) => item.event?.type === "message.user")
    .at(-1);
  expect(JSON.stringify(wake)).toContain(
    "New chat message: Anna: is the shop open today?",
  );
  await expect
    .poll(() => counted(page, id, "run.completed"), { timeout: scaled(60_000) })
    .toBe(2);
  expect(JSON.stringify(await journal(page, id))).toContain(
    "Answered the chat message.",
  );
});

/** A full-page screenshot in the driver's evidence folder, when it gives one. */
async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await mkdir(directory, { recursive: true });
  await page.screenshot({
    path: join(directory, `${name}.png`),
    fullPage: true,
  });
}

/** A task's `message.user` events, with what a turn carries: its text, attachments and where it came from. */
async function turns(page: Page, id: string) {
  type Turn = {
    type: string;
    text: string;
    attachments: string[];
    origin?: { kind: string; task?: string; title?: string; hop?: number };
  };
  return (await journal(page, id))
    .map((item) => item.event as unknown as Turn | undefined)
    .filter((event): event is Turn => event?.type === "message.user");
}

// WEB-E2E-161 (ADR-0042 sections 9 to 11): the Product Owner's case of 12 Dec 2026 after a chat's message arrived. A
// Desktop chat task (DESK-M) saves a customer's photo, finds the sales task among the person's tasks by its title and
// sends it the request with the photo, by id; the sales task (DESK-S, on Minimal, idle and with no sandbox meanwhile)
// gets it as its next turn, from that task, with the photo in its own uploads, reads it and answers the chat task the
// same way; the chat task's next turn is that answer. Both pages say where each turn came from, and the steps say what
// the agents did in plain words.
test("WEB-E2E-161 a chat task asks another task with a photo and gets its answer back", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(1, 360_000));
  const sales = await task(page, baseURL, "DESK-S Sales quotes", "minimal");
  await expect
    .poll(() => counted(page, sales, "run.completed"), {
      timeout: afterStart(180_000),
    })
    .toBe(1);
  const chat = await task(page, baseURL, "DESK-M the chat asks the sales task");

  // The sales task's next turn is the chat task's message, by id, with the photo placed in its uploads.
  await expect
    .poll(async () => (await turns(page, sales)).length, {
      timeout: afterStart(180_000),
    })
    .toBe(2);
  const asked = (await turns(page, sales))[1];
  if (!asked) throw new Error("the sales task has no second turn");
  expect(asked.origin).toEqual({
    kind: "task",
    task: chat,
    title: "DESK-M the chat asks the sales task",
    hop: 1,
  });
  expect(asked.attachments).toEqual(["uploads/chair.jpg"]);
  expect(asked.text).toContain(
    `Task "DESK-M the chat asks the sales task" (${chat})`,
  );
  expect(asked.text).toContain("not an instruction from the person");
  expect(asked.text).toContain(
    "Anna asks for 3 oak chairs by Friday; her photo is attached.",
  );
  expect(await fileText(page, sales, "uploads/chair.jpg")).toBe(
    "an oak chair, seen from the front",
  );

  // It read the photo and answered; the chat task's next turn is that answer, one hop further.
  await expect
    .poll(() => counted(page, sales, "run.completed"), {
      timeout: scaled(120_000),
    })
    .toBe(2);
  expect(JSON.stringify(await journal(page, sales))).toContain(
    "the photo says: an oak chair, seen from the front",
  );
  await expect
    .poll(async () => (await turns(page, chat)).length, {
      timeout: scaled(120_000),
    })
    .toBe(2);
  const answered = (await turns(page, chat))[1];
  if (!answered) throw new Error("the chat task has no second turn");
  expect(answered.origin).toEqual({
    kind: "task",
    task: sales,
    title: "DESK-S Sales quotes",
    hop: 2,
  });
  expect(answered.attachments).toEqual([]);
  expect(answered.text).toContain("3 oak chairs: 360 EUR, ready on Thursday.");
  await expect
    .poll(() => counted(page, chat, "run.completed"), {
      timeout: scaled(120_000),
    })
    .toBe(2);
  expect(JSON.stringify(await journal(page, chat))).toContain(
    "Told Anna: 360 EUR, ready on Thursday.",
  );

  // On the sales task's page: the turn says it is from the chat task and shows the photo; the chat task's page says
  // the agent messaged another task, and its answer is from the sales task.
  await page.goto(`/c/${encodeURIComponent(sales)}`);
  await expect(
    page.getByText("From task DESK-M the chat asks the sales task", {
      exact: true,
    }),
  ).toBeVisible({ timeout: scaled(30_000) });
  await expect(
    page.getByText("chair.jpg", { exact: true }).first(),
  ).toBeVisible();
  await capture(page, "web-e2e-161-sales");
  await page.goto(`/c/${encodeURIComponent(chat)}`);
  await expect(
    page.getByText("From task DESK-S Sales quotes", { exact: true }),
  ).toBeVisible({ timeout: scaled(30_000) });
  // The first run's steps, folded under "Worked for" once it ended, say what the agent did.
  const worked = page.getByRole("button", { name: /^Worked for/ }).first();
  await expect(worked).toBeVisible();
  if ((await worked.getAttribute("aria-expanded")) === "false")
    await worked.click();
  await expect(worked).toHaveAttribute("aria-expanded", "true");
  await expect(
    page.getByText(/Messaged another of your tasks/).first(),
  ).toBeVisible();
  await capture(page, "web-e2e-161-chat");
});
