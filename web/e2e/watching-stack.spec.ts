import { readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { done, mine, say, task, notSent, working, writing } from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Watchers as a person meets them on the page, on the real stack (ADR-0042). Before, the page's part was only tried on the
// fake front and the server's part without a page (the function lists of 27 Dec 2026).
test.skip(
  process.env.TQA_STACK_SUITE !== "watching",
  "Requires the watching stack suite",
);

/** Two reports of one watcher are at least this far apart (tqa-runtime's pace). */
const PACE_MS = 10_000;
const from = (page: Page, watcher: string) =>
  page.getByRole("article", { name: `Watcher ${watcher}`, exact: true });
const stop = (page: Page) =>
  page.getByRole("button", { name: "Stop watchers", exact: true });
/** Something new for a watcher that looks for files: an upload, as a stand-in for a chat's or a shop's next event. */
async function happens(page: Page, baseURL: string, id: string, name: string) {
  const uploaded = await page.request.post(
    `/api/v1/conversations/${id}/uploads?name=${name}.txt`,
    {
      headers: { Origin: baseURL, "content-type": "application/octet-stream" },
      data: Buffer.from(`${name} rang`),
    },
  );
  expect(uploaded.status()).toBe(201);
}
async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (directory)
    await page.screenshot({ path: join(directory, `${name}.png`) });
}

test("WEB-E2E-336 a report is shown as the watcher's; the ones that wait are one line, and its button drops them", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Door and post");
  await say(page, "Watch the door and the post for me.");
  await done(page);
  await expect(page.getByText("Watching: 2")).toBeVisible();

  // The first ring wakes the task by itself. The person wrote once, and the page says whose the second message is.
  await happens(page, baseURL, id, "door-1");
  await expect(from(page, "w1")).toContainText("door-1 rang", {
    timeout: scaled(30_000),
  });
  await expect(mine(page)).toHaveCount(1);
  await working(page);
  await capture(page, "watcher-woke");
  // While the agent answers it, the post comes and the door rings twice more. All of it goes on once the run has ended:
  // the post first, and what the door reported waits, in one line, where it can be dropped.
  await happens(page, baseURL, id, "post-1");
  await page.waitForTimeout(1_000);
  await happens(page, baseURL, id, "door-2");
  await page.waitForTimeout(PACE_MS + 1_000);
  await happens(page, baseURL, id, "door-3");
  await expect(page.getByText("The first ring is answered.")).toBeVisible({
    timeout: scaled(60_000),
  });
  await expect(from(page, "w2")).toContainText("post-1 rang", {
    timeout: scaled(30_000),
  });
  const line = notSent(page).getByRole("listitem");
  await expect(line).toHaveCount(1);
  await expect(line).toContainText(
    "Goes to the agent when it finishes: Watcher w1",
  );
  await expect(line).toContainText("door-2 rang door-3 rang");
  await capture(page, "reports-wait");
  await line.getByRole("button", { name: /^Cancel/ }).click();
  await expect(line).toHaveCount(0);
  await expect(page.getByText("The post is answered.")).toBeVisible({
    timeout: scaled(60_000),
  });
  await done(page);
  // What was dropped never comes, and the watcher goes on.
  await expect(page.getByText("door-2 rang")).toHaveCount(0);
  await happens(page, baseURL, id, "door-4");
  await expect(page.getByText("door-4 rang")).toBeVisible({
    timeout: scaled(30_000),
  });
  await done(page);
  await expect(page.getByText("door-3 rang")).toHaveCount(0);
  await expect(page.getByText("Watching: 2")).toBeVisible();
});

test("WEB-E2E-337 Stop watchers pressed in two windows at once ends the watcher once, and its command with it", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Beating");
  await say(page, "Keep the watcher beating.");
  await done(page);
  const other = await page.context().newPage();
  await other.goto(`/c/${id}`);
  const both = [page, other];
  for (const each of both)
    await expect(each.getByText("Watching: 1")).toBeVisible();
  // It has beaten for a while.
  await page.waitForTimeout(3_000);
  // At once: a click that waits for the button would come after the other window's had taken it away.
  const buttons = await Promise.all(
    both.map((each) => stop(each).elementHandle()),
  );
  await Promise.all(
    buttons.map((button) =>
      button?.evaluate((element) => {
        (element as HTMLButtonElement).click();
      }),
    ),
  );
  const cut = Date.now() / 1000;
  for (const each of both) {
    await expect(each.getByText("Watching: 1")).toHaveCount(0);
    await expect(
      each.getByText("Watcher w1 was stopped with Stop watchers."),
    ).toHaveCount(1);
    await expect(each.getByText("The watchers weren’t stopped.")).toHaveCount(
      0,
    );
  }
  await page.waitForTimeout(17_000);
  await expect(from(page, "w1")).toHaveCount(0);
  // Its command is dead too: it wrote until the press, and nothing soon after.
  const got = await page.request.get(
    `/api/v1/conversations/${id}/files/download?path=watcher-beats.txt`,
  );
  expect(got.status()).toBe(200);
  const beats = (await got.text()).trim().split("\n").map(Number);
  expect(beats.some((at) => at >= cut - 5 && at <= cut)).toBe(true);
  expect(beats.at(-1) ?? 0, "the last beat").toBeLessThan(cut + 10);
});

test("WEB-E2E-338 a watcher that prints without end is bounded, and the task still listens to its person", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 420_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const most = Number(process.env.TQA_WATCHING_WAKES);
  expect(most, "the driver says how many wakes an hour has").toBeGreaterThan(2);
  await signedIn(page);
  await task(page, baseURL, "Noise");
  await say(page, "Listen to the noise.");
  await done(page);
  const began = Date.now();
  await expect(from(page, "w1").first()).toContainText(/noise \d+/, {
    timeout: scaled(30_000),
  });
  // The first goes at once with what there was; from the second on there are twenty lines at the most, the rest counted.
  await expect(from(page, "w1")).toHaveCount(2, { timeout: scaled(30_000) });
  const second = await from(page, "w1").nth(1).innerText();
  expect(second.match(/noise \d+/g)?.length ?? 0).toBeLessThanOrEqual(20);
  expect(second).toMatch(/\d+ more lines were left out/);
  await capture(page, "noise");
  await say(page, "Are you still there?");
  await expect(mine(page)).toHaveCount(2, { timeout: scaled(60_000) });
  // The hour's bound is said once, in the person's words, and nothing wakes the task any more.
  const bound = page.getByText(
    `Watchers woke this task ${String(most)} times in the last hour`,
  );
  await expect(bound).toBeVisible({
    timeout: scaled(PACE_MS * (most + 6)),
  });
  expect(
    Date.now() - began,
    "one report in ten seconds at the most",
  ).toBeGreaterThan(PACE_MS * (most - 1));
  await done(page);
  const reports = await from(page, "w1").count();
  expect(reports, "every wake allowed, and the word that it was the last").toBe(
    most + 1,
  );
  await page.waitForTimeout(PACE_MS * 2.5);
  await expect(from(page, "w1")).toHaveCount(reports);
  await capture(page, "noise-bounded");
  await stop(page).click();
  await expect(page.getByText("Watching: 1")).toHaveCount(0);
});

/** Asks the driver (demo_watching) to end the task's environment, and waits until it is gone. */
async function loseEnvironment(id: string) {
  const folder = process.env.TQA_WATCHING_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_WATCHING_MARKERS");
  const read = (name: string) =>
    readFile(join(folder, name), "utf8").catch(() => null);
  await rm(join(folder, "killed"), { force: true });
  // Whole or not at all: the driver reads the request once it exists.
  await writeFile(join(folder, "kill-wanted.partial"), id);
  await rename(
    join(folder, "kill-wanted.partial"),
    join(folder, "kill-wanted"),
  );
  await expect
    .poll(
      async () => {
        const failed = await read("kill-failed");
        if (failed) throw new Error(`The driver failed: ${failed}`);
        return (await read("killed")) !== null;
      },
      { timeout: scaled(60_000) },
    )
    .toBe(true);
}

test("WEB-E2E-339 a watcher with its key in a file signs in again by itself after its environment was lost", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Key");
  await say(page, "Watch with a key of its own.");
  await expect(from(page, "w1")).toContainText("signed in with key", {
    timeout: afterStart(60_000),
  });
  await done(page);
  await loseEnvironment(id);
  // Nobody writes: the task wakes, starts the watcher again, and that one reads the key.
  await expect(
    from(page, "w1").filter({
      hasText: "Ended: its sandbox stopped unexpectedly",
    }),
  ).toBeVisible({ timeout: scaled(60_000) });
  await expect(page.getByText("I started it again.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await expect(page.getByText("It is signed in again.")).toBeVisible({
    timeout: scaled(60_000),
  });
  await done(page);
  await expect(page.getByText("Watching: 1")).toBeVisible();
  await expect(mine(page)).toHaveCount(1);
  // Only its own user may read the key, in the new environment too.
  const events = await page.request.get(
    `/api/v1/conversations/${id}/events?after=0&limit=1000`,
    { headers: writing(baseURL) },
  );
  expect(await events.text()).toContain("rights 600");
  await capture(page, "signed-in-again");
});
