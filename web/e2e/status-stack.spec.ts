import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { capture } from "./evidence";
import { scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Settings › Status while something is really broken: the page a person opens exactly then. Until 27 Dec 2026 the
// real stack only ever showed it green (WEB-E2E-022). Faults are the driver's (deploy/tests/demo_status.py).
test.skip(
  process.env.TQA_STACK_SUITE !== "status",
  "Requires the status stack suite",
);

type Fault = "engine" | "image" | "old" | "database" | "none";
async function fault(wanted: Fault) {
  const folder = process.env.TQA_STATUS_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_STATUS_MARKERS");
  await mkdir(folder, { recursive: true });
  await rm(join(folder, "fault-set"), { force: true });
  await writeFile(join(folder, "asked"), wanted);
  await rename(join(folder, "asked"), join(folder, "fault-wanted"));
  const read = (name: string) =>
    readFile(join(folder, name), "utf8").catch(() => null);
  await expect
    .poll(async () => (await read("fault-failed")) ?? read("fault-set"), {
      timeout: scaled(120_000),
    })
    .toBe(wanted);
}

const CHECKS = [
  "Database",
  "Key store",
  "Environment engine",
  "Agent image",
  "Agent version",
];
/** The checks that the page explains as failing, by their headings. */
const problems = async (page: Page) =>
  (await page.getByRole("heading", { level: 2 }).allTextContents()).filter(
    (heading) => CHECKS.includes(heading),
  );
const canStart = (page: Page) =>
  page.getByText("New tasks can start.", { exact: true });
const again = (page: Page) =>
  page.getByRole("button", { name: "Check again" }).click();

async function green(page: Page) {
  await signedIn(page);
  await page.goto("/settings/status");
  await expect(canStart(page)).toBeVisible({ timeout: scaled(30_000) });
  expect(await problems(page)).toEqual([]);
}
/** Mended, the page says so by itself: it reads again every 30 s, and nobody presses anything. */
async function greenAgain(page: Page) {
  await fault("none");
  await expect(canStart(page)).toBeVisible({ timeout: scaled(90_000) });
  expect(await problems(page)).toEqual([]);
}
test.afterEach(async () => {
  await fault("none");
});

for (const [id, broken, what, name, words] of [
  [
    "WEB-E2E-310",
    "engine",
    "the engine away",
    "Environment engine",
    "The gateway can't reach Docker, which runs environments.",
  ],
  [
    "WEB-E2E-311",
    "image",
    "the agent's image gone",
    "Agent image",
    "The agent's image is missing on the engine host.",
  ],
  [
    "WEB-E2E-312",
    "old",
    "the agent's image too old",
    "Agent version",
    "The agent's image is older than this gateway.",
  ],
] as const)
  test(`${id} Status with ${what} names that problem and no other`, async ({
    page,
  }) => {
    test.setTimeout(scaled(420_000));
    await green(page);
    await fault(broken);
    await again(page);
    await expect(page.getByRole("region", { name })).toContainText(words, {
      timeout: scaled(60_000),
    });
    await capture(page, `stack-status-${broken}`);
    // Whoever reads it does what it says: a second problem that isn't one sends them to rebuild a good image.
    expect(await problems(page)).toEqual([name]);
    await expect(
      page.getByText("New tasks can't start: 1 problem below."),
    ).toBeVisible();
    await greenAgain(page);
  });

test("WEB-E2E-313 Status with the database away says so, and not that new tasks can start", async ({
  page,
}) => {
  test.setTimeout(scaled(420_000));
  await green(page);
  await fault("database");
  await again(page);
  await expect(canStart(page)).toHaveCount(0, { timeout: scaled(60_000) });
  // Nobody can ask who the reader is without the database, so the page says what it knows: the gateway didn't answer.
  await expect(
    page.getByText(
      "The gateway can't be read right now: it or its database may be away.",
    ),
  ).toBeVisible();
  await capture(page, "stack-status-database");
  await greenAgain(page);
});
