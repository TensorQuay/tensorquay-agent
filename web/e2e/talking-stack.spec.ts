import { expect, test, type Page } from "@playwright/test";

import { box, done, say, task, waiting, writing } from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// One person's tasks that talk to each other, on the real stack (ADR-0042 sections 9 to 11): several at once, many files,
// two on one workspace, and what holds them when no person is there (the function lists of 27 Dec 2026).
test.skip(
  process.env.TQA_STACK_SUITE !== "watching",
  "Requires the watching stack suite",
);

const from = (page: Page, title: string) =>
  page.getByRole("article", { name: `From task ${title}`, exact: true });
/** A task's stored events as text: what its tools answered stands there. */
async function stored(page: Page, baseURL: string, id: string) {
  const events = await page.request.get(
    `/api/v1/conversations/${id}/events?after=0&limit=1000`,
    { headers: writing(baseURL) },
  );
  expect(events.status()).toBe(200);
  return events.text();
}
/** A task beside the one on `page`, in a tab of its own, asked for something. */
async function beside(
  page: Page,
  baseURL: string,
  title: string,
  text: string,
) {
  const tab = await page.context().newPage();
  const id = await task(tab, baseURL, title);
  await say(tab, text);
  return { tab, id };
}

test("WEB-E2E-360 five tasks write to one that is at work: each message waits, goes as a turn of its own, and none is lost", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(3, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "Office");
  await say(page, "Run the office.");
  // One window after another: without HTTPS a browser has six connections for them all (WEB-E2E-364).
  for (let n = 1; n <= 5; n += 1) {
    const { tab } = await beside(
      page,
      baseURL,
      `Order ${String(n)}`,
      `Take order ${String(n)} to the office.`,
    );
    await done(tab);
    await expect(tab.getByText("The office has it.")).toBeVisible();
    await tab.close();
  }
  await expect(page.getByText("The office is free again.")).toBeVisible({
    timeout: afterStart(90_000),
  });
  for (let n = 1; n <= 5; n += 1)
    await expect(from(page, `Order ${String(n)}`)).toContainText(
      `Order ${String(n)}: ${String(n)} chairs.`,
      { timeout: scaled(60_000) },
    );
  await expect(page.getByText("Noted in the office.")).toHaveCount(5, {
    timeout: scaled(60_000),
  });
  await done(page);
  await expect(waiting(page).getByRole("listitem")).toHaveCount(0);
  await expect(page.getByRole("article", { name: /^From task / })).toHaveCount(
    5,
  );
});

test("WEB-E2E-361 thirty-two files go along with a task's message, and every byte arrives", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const archive = await task(page, baseURL, "Archive");
  await say(page, "Keep the archive.");
  await done(page);
  const { tab, id } = await beside(
    page,
    baseURL,
    "Files",
    "Bring all files to the archive.",
  );
  await done(tab, 120_000);
  await expect(from(page, "Files")).toContainText("Please keep these.", {
    timeout: scaled(60_000),
  });
  await expect(page.getByText("All files are in the archive.")).toBeVisible({
    timeout: scaled(60_000),
  });
  const sum = /[0-9a-f]{64}(?=  -)/;
  const sent = sum.exec(await stored(tab, baseURL, id))?.[0];
  const arrived = await stored(page, baseURL, archive);
  expect(sent).toMatch(/^[0-9a-f]{64}$/);
  expect(arrived).toContain("32\\n");
  expect(sum.exec(arrived)?.[0]).toBe(sent);
  await tab.close();
});

test("WEB-E2E-362 two tasks on one workspace: the message waits for the workspace, is answered, and nothing stands still", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(4, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const one = await task(page, baseURL, "Neighbour one");
  const made = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: {
      title: "Neighbour two",
      model_route: "local",
      workspace_id: one,
    },
  });
  expect(made.status()).toBe(201);
  const { id: two } = (await made.json()) as { id: string };
  const other = await page.context().newPage();
  await other.goto(`/c/${two}`);
  await expect(box(other)).toBeEnabled();
  await say(other, "Wait here for my neighbour.");
  await done(other);
  await say(page, "Ask my neighbour here.");
  await expect(page.getByText("I asked.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  // Nobody writes any more: each gets the workspace in its turn.
  await expect(from(other, "Neighbour one")).toContainText(
    "What is on the note?",
    { timeout: afterStart(120_000) },
  );
  await expect(other.getByText("I answered.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  expect(await stored(other, baseURL, two)).toContain("milk, two");
  await expect(from(page, "Neighbour two")).toContainText("Milk, two.", {
    timeout: afterStart(120_000),
  });
  await expect(page.getByText("Thank you, neighbour.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);
});

test("WEB-E2E-363 a watcher lets a task write to another without its person, as often as an hour's wakes allow and no more", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 420_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const most = Number(process.env.TQA_WATCHING_WAKES);
  expect(most, "more than tasks may write in a row").toBeGreaterThan(3);
  await signedIn(page);
  await task(page, baseURL, "Counter");
  await say(page, "Count the ticks.");
  await done(page);
  const { tab } = await beside(page, baseURL, "Ticker", "Pass every tick on.");
  // Each wake starts the count of messages in a row again, so more than three go; the hour's wakes are the bound.
  await expect(from(page, "Ticker")).toHaveCount(most, {
    timeout: afterStart(20_000 * most),
  });
  await expect(
    tab.getByText(
      `Watchers woke this task ${String(most)} times in the last hour`,
    ),
  ).toBeVisible({ timeout: scaled(60_000) });
  await tab.getByRole("button", { name: "Stop watchers", exact: true }).click();
  await expect(tab.getByText("Watching: 1")).toHaveCount(0);
  await done(tab);
  await done(page);
  // The word that it was the last wake is a turn too, and the scripted agent passes that on as well.
  await page.waitForTimeout(25_000);
  await expect(from(page, "Ticker")).toHaveCount(most + 1);
});

// This stack has no HTTPS, so its browser speaks HTTP/1.1 and has six connections to it; each open task keeps one for its
// live events. With six windows nothing is left for anything else, and every page says that the server can't be reached
// (docs/user-guide/tasks.md, found on 28 Dec 2026). Five are promised.
test("WEB-E2E-364 five windows with a task each work side by side without HTTPS", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(5, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  expect(baseURL).toMatch(/^http:/);
  await signedIn(page);
  await page.goto("/workspaces");
  const windows = [];
  for (let n = 1; n <= 5; n += 1)
    windows.push(
      await beside(
        page,
        baseURL,
        `Window ${String(n)}`,
        "Answer in this window.",
      ),
    );
  for (const { tab } of windows) {
    await done(tab);
    await expect(tab.getByText("Here I am.")).toBeVisible();
  }
  // All of them open: each still sends, and is answered.
  for (const { tab } of windows) await say(tab, "And again.");
  for (const { tab } of windows) {
    await expect(tab.getByText("Here I am again.")).toBeVisible({
      timeout: scaled(60_000),
    });
    await expect(tab.getByText("The server could not be reached.")).toHaveCount(
      0,
    );
    await tab.close();
  }
});
