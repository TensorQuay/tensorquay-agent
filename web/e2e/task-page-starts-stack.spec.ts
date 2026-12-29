import { readFile, rename, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// WEB-E2E-278: WEB-U-820 on the real stack. A task's environment starts and runs out of memory while it loads the task's
// long history, three times, and the fourth goes on. The driver (deploy/tests/demo_task_page_starts.py) fills the history,
// freezes the idle environment, ends it once the message was handed to it, and leaves each of the next three too little memory; the gateway starts them after 0, 5 and
// 15 s and the good one after 45 (manager/losses.rs). All that time the message sent meanwhile is on the page once, and the
// page that sent it never says Done. A second tab, opened in the middle, may for under half a second while the long history
// arrives (0.14 s on 29 Dec 2026, on a slow runner; the message stands there). On 18.6.4 it was gone between two starts.

test.skip(!process.env.TQA_STACK_URL, "Requires the owned task-page stack");

// The scripted model answers by a task's first message (fixtures/task-page.json).
const FIRST = "Start four times, please.";
const FIRST_ANSWER = "The first environment is ready.";
const MESSAGE = "Answer after three failed starts.";
const ANSWER = "The fourth environment started, and here is the answer.";
const EVERY_MS = 100;
/** How long a second tab may say Done in all while the history arrives; the fault itself lasted 0.7 s and more. */
const BLINK_MS = 500;
/** The waits before the four starts. */
const WAITS_MS = 65_000;

test.beforeAll(async ({ browser, baseURL }) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const page = await browser.newPage({ baseURL });
  try {
    await signedIn(page);
  } finally {
    await page.close();
  }
});

/** The driver's marker `name` once it is there, or its own failure. */
async function marker(name: string, timeout: number) {
  const directory = process.env.TQA_TASK_PAGE_STARTS_MARKERS;
  if (!directory)
    throw new Error("The driver must start TQA_TASK_PAGE_STARTS_MARKERS");
  const read = (file: string) =>
    readFile(join(directory, file), "utf8").catch(() => null);
  let text: string | null = null;
  await expect
    .poll(
      async () => {
        const failed = await read("kill-failed");
        if (failed) throw new Error(`The driver failed: ${failed}`);
        text = await read(name);
        return text !== null;
      },
      { timeout },
    )
    .toBe(true);
  return text ?? "";
}

/** Asks the driver for `name` with the task's id. */
async function ask(name: string, task: string) {
  const directory = process.env.TQA_TASK_PAGE_STARTS_MARKERS ?? "";
  // Whole or not at all: the driver reads the request once it exists.
  await writeFile(join(directory, `${name}.partial`), task);
  await rename(join(directory, `${name}.partial`), join(directory, name));
}

type Look = { at: number; times: number; status: string };

/** Looks at the page every 100 ms: how often the message stands in the talk, and what the header says. */
function look({ message, every }: { message: string; every: number }) {
  const looks: Look[] = [];
  (window as unknown as { __looks: Look[] }).__looks = looks;
  setInterval(() => {
    const talk = document.querySelector("main");
    if (!talk) return;
    let times = 0;
    const words = document.createTreeWalker(talk, NodeFilter.SHOW_TEXT);
    while (words.nextNode()) {
      const { parentElement, textContent } = words.currentNode;
      // The task's title begins as its first message; what the box holds is not sent yet.
      if (
        textContent?.trim() === message &&
        !parentElement?.closest('h1, textarea, [aria-label="Task header"]')
      )
        times += 1;
    }
    const status = talk.querySelector('[aria-label="Run status"]');
    looks.push({
      at: Math.round(performance.now()),
      times,
      status: status?.textContent ?? "",
    });
  }, every);
}

/** What the page showed from the first look that had the message on. */
async function seen(page: Page) {
  const looks = await page.evaluate(
    () => (window as unknown as { __looks: Look[] }).__looks,
  );
  return looks.slice(looks.findIndex(({ times }) => times > 0));
}

/** How long the header said Done in all, in the looks before `until`: from each such look to the next look. */
function saidDone(looks: Look[], until: number) {
  let total = 0;
  let since: number | null = null;
  for (const { at, status } of looks) {
    if (at >= until) break;
    if (since !== null) total += at - since;
    since = /^Done/.test(status) ? at : null;
  }
  return total;
}

/** The looks in a row that say the same, as one line each: what a failure shows. */
const story = (looks: Look[]) =>
  looks
    .filter(
      ({ times, status }, index) =>
        times !== looks[index - 1]?.times ||
        status.replace(/\d+/g, "") !==
          looks[index - 1]?.status.replace(/\d+/g, ""),
    )
    .map(({ at, times, status }) => `${at} ms: ${times} times, "${status}"`);

test("WEB-E2E-278 a message stays on the page through three failed starts and a good one", async ({
  page,
  context,
}) => {
  test.setTimeout(budget(2, 240_000));
  await context.addInitScript(look, { message: MESSAGE, every: EVERY_MS });
  // The session beforeAll kept: with the suite's other files this would be one sign-in more than a minute allows.
  await signedIn(page);
  const input = page.getByRole("textbox", { name: "Message" });
  await input.fill(FIRST);
  await input.press("Enter");
  await expect(page).toHaveURL(/\/c\/[^/]+$/);
  const status = page.getByLabel("Run status");
  await expect(status).toHaveText(/^Done/, { timeout: afterStart(60_000) });
  const task = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  await ask("fill-wanted", task);
  await marker("filled", scaled(60_000));
  await ask("starve-wanted", task);
  await marker("starve-watching", scaled(30_000));
  // Its environment is frozen and still linked: the gateway hands it the message, and only then it ends. The message
  // goes the moment the task opens: the header says Done from the task's record, before its long history is in.
  await page.reload();
  await expect(status).toHaveText(/^Done/, { timeout: scaled(60_000) });
  await input.fill(MESSAGE);
  await input.press("Enter");
  const there = await page
    .getByRole("region", { name: "Transcript" })
    .getByText(FIRST_ANSWER)
    .count();
  console.log(`WEB-E2E-278 sent with the history on the page: ${there > 0}`);
  await expect(input).toHaveValue("");
  await ask("starve-sent", task);
  // A second tab, opened in the middle of it.
  const second = await context.newPage();
  await second.goto(page.url());

  const containers = (
    await marker("starved", afterStart(WAITS_MS + 60_000))
  ).split(" ");
  expect(new Set(containers).size).toBe(3);
  await expect(page.getByText(ANSWER), "no run yet").toHaveCount(0);

  for (const [name, tab] of [
    ["the tab that sent it", page],
    ["a second tab", second],
  ] as const) {
    await expect(tab.getByText(ANSWER)).toBeVisible({
      timeout: afterStart(WAITS_MS + 60_000),
    });
    const answered = await tab.evaluate(() => performance.now());
    await expect(tab.getByLabel("Run status")).toHaveText(/^Done/);
    const looks = await seen(tab);
    const told = `${name}:\n${story(looks).join("\n")}`;
    console.log(`WEB-E2E-278 ${told}`);
    // Looked at all the time: a page that wasn't can't say that the message never went.
    const waited = answered - (looks[0]?.at ?? 0);
    expect(waited, told).toBeGreaterThan(WAITS_MS / 2);
    const gaps = looks.map(
      ({ at }, index) => at - (looks[index - 1]?.at ?? at),
    );
    expect(Math.max(...gaps), `${name}: the longest time unseen`).toBeLessThan(
      1_000,
    );
    // Counted, so that a failure shows the story and not a thousand looks.
    const without = looks.filter(({ times }) => times !== 1);
    expect(without.length, `${told}\nlooks without the message once`).toBe(0);
    const done = saidDone(looks, answered - 1_000);
    const words = `${told}\nhow long it said Done in all before the answer, in ms`;
    if (tab === page) expect(done, words).toBe(0);
    else expect(done, words).toBeLessThan(BLINK_MS);
  }
});
