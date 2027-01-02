import { writeFile } from "node:fs/promises";

import { expect, test, type Page } from "@playwright/test";

import { limit } from "./everyday";
import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// WEB-E2E-286 and 287: a microVM task whose page is open goes to rest after its idle time like any other, and stays at
// rest: only a person's press, or a view a person opens, starts it again (ADR-0030, amended 27 Dec 2026).
test.skip(
  process.env.TQA_STACK_BACKEND !== "firecracker",
  "On Docker a workspace is read without its sandbox",
);

const IDLE_S = 20;
/** How long each situation is watched: the idle time, then twice as long again at rest. */
const WATCH_S = Number(process.env.TQA_WATCH_S ?? 65);

/** The situations watched to their end, for the driver: a run that watched too little is no pass. */
let watched = 0;

/** A finished run of a new task, its sandbox to sleep after 20 s, and a watch over it. */
async function finished(
  page: Page,
  baseURL: string | undefined,
  [phrase, answer]: [string, string],
) {
  await bootstrap(page);
  const putBack = await limit(
    page,
    baseURL ?? "",
    "sandbox.idle_seconds",
    IDLE_S,
  );

  const asked: { at: number; what: string }[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (/\/(files|runs)\b/.test(url.pathname) && !/admin/.test(url.pathname))
      asked.push({
        at: Date.now(),
        what: url.pathname.replace(/^.*?\/(files|runs)/, "$1") + url.search,
      });
  });
  await page.goto("/");
  const input = page.getByRole("textbox", { name: "Message" });
  await input.fill(phrase);
  await input.press("Enter");
  await expect(page.getByText(answer)).toBeVisible({
    timeout: afterStart(90_000),
  });
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/);
  const id = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  const awake = async () => {
    const listed = await page.request.get("/api/v1/admin/sandboxes");
    const { items } = (await listed.json()) as {
      items: { conversation_id: string }[];
    };
    return items.some((item) => item.conversation_id === id);
  };

  /** Watches one situation and says when the sandbox went and came, and what the page had asked just before it came. */
  const watch = async (name: string, each?: () => Promise<void>) => {
    const from = Date.now();
    const second = (at: number) => Math.round((at - from) / 100) / 10;
    const first = asked.length;
    let was = await awake();
    const seen = [`${was ? "awake" : "at rest"} at 0`];
    let starts = 0;
    let next = from + 10_000;
    while (Date.now() < from + WATCH_S * 1000) {
      const is = await awake();
      if (is !== was) {
        const now = Date.now();
        if (is) starts += 1;
        const before = asked.filter((item) => item.at > now - 4_000).at(-1);
        seen.push(
          is
            ? `started at ${second(now)} (asked: ${before?.what ?? "nothing"})`
            : `went to rest at ${second(now)}`,
        );
        was = is;
      }
      if (each && Date.now() >= next) {
        next += 10_000;
        await each();
      }
      await page.waitForTimeout(250);
    }
    const kinds = [...new Set(asked.slice(first).map((item) => item.what))];
    console.log(
      `WATCHED ${name}: ${seen.join("; ")}; ${asked.length - first} reads: ${kinds.join(" ")}`,
    );
    watched += 1;
    return { starts, awake: was };
  };
  /** The task gone to rest, so that what follows starts it or doesn't. */
  const rest = () =>
    expect.poll(awake, { timeout: (IDLE_S + 40) * 1000 }).toBe(false);
  /** The installation's own idle time again, and what was watched, for the driver. */
  const end = async () => {
    await putBack();
    const result = process.env.TQA_STACK_RESULT;
    if (result)
      await writeFile(result, JSON.stringify({ watched, idle: "put back" }), {
        mode: 0o600,
      });
  };
  return { watch, rest, end };
}

/** The person comes back to the tab. */
const back = (page: Page) =>
  page.evaluate(() => {
    window.dispatchEvent(new Event("visibilitychange"));
  });
const quiet = { starts: 0, awake: false };

test("WEB-E2E-286 an open page lets a microVM go to rest, and never starts it by itself", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 600_000));
  const { watch, rest, end } = await finished(page, baseURL, [
    "Three pictures for the wall",
    "Three for the wall",
  ]);
  const returning = () => back(page);

  const alone = await watch("left alone");
  const returned = await watch("looked at again every 10 s", returning);
  await rest();
  await page.reload();
  const loaded = await watch("loaded again");
  await rest();
  await page
    .getByRole("region", { name: "Task header" })
    .getByRole("button", { name: "Files", exact: true })
    .click();
  const files = await watch("with the files open", returning);
  await page.getByRole("tab", { name: "Changes" }).click();
  const changes = await watch("with the changes open", returning);
  // The panel left open comes with the page: nobody pressed for it.
  await rest();
  await page.reload();
  const left = await watch("loaded with the panel left open", returning);
  await end();

  expect.soft(alone, "left alone").toEqual(quiet);
  expect.soft(returned, "looked at again").toEqual(quiet);
  expect.soft(loaded, "loaded again").toEqual(quiet);
  expect.soft(left, "loaded with the panel left open").toEqual(quiet);
  // Opening a view is a person's act: one start for it, then rest like any other.
  expect.soft(files, "with the files open").toEqual({ ...quiet, starts: 1 });
  expect.soft(changes.starts, "with the changes open").toBeLessThanOrEqual(1);
  expect.soft(changes.awake, "with the changes open").toBe(false);
});

test("WEB-E2E-287 a question that failed is asked again without starting the microVM", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 600_000));
  const { watch, rest, end } = await finished(page, baseURL, [
    "Many small files",
    "Wrote a thousand small files.",
  ]);
  const many = await watch("untouched after a run of 1,000 files");
  // Every answer lost on its way, whatever the gateway did for it; only its word that the task rests comes through.
  await page.route("**/runs/*/changes*", async (route) => {
    const answer = await route.fetch();
    if (answer.status() === 409) await route.fulfill({ response: answer });
    else await route.fulfill({ status: 502, body: "" });
  });
  await rest();
  await page.reload();
  const failing = await watch("loaded again, every answer lost");
  await end();
  expect.soft(many, "after a run of 1,000 files").toEqual(quiet);
  expect.soft(failing, "every answer lost").toEqual(quiet);
});
