import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { box, done, say, status, task } from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Going back on the real stack (ADR-0048), on Docker and in microVMs. The provider refuses every request that holds one
// word, new or old (deploy/tests/strict_model.py): a task goes on only when that word has really left what the agent sends.
// Before, the page's part was only tried on the fake front, and the server's without a page.
test.skip(
  process.env.TQA_STACK_SUITE !== "going-back",
  "Requires the going-back stack suite",
);

/** What the provider refuses (strict_model.WORD). */
const WORD = "saltpetre";
const fold = (page: Page) => page.getByRole("region", { name: "Left out" });
const dialog = (page: Page) => page.getByRole("dialog");
const failed = (page: Page) =>
  expect(status(page)).toHaveText(/^Failed/, { timeout: afterStart(60_000) });

async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (directory)
    await page.screenshot({ path: join(directory, `${name}.png`) });
}
/** Asks the driver (demo_going_back.Provider) for what the browser can't do, and gives its answer. */
async function ask<Answer>(request: object) {
  const folder = process.env.TQA_GOING_BACK_MARKERS;
  if (!folder) throw new Error("The driver must supply its markers");
  await mkdir(folder, { recursive: true });
  await rm(join(folder, "answer"), { force: true });
  // Whole or not at all: the driver reads the request once it exists.
  await writeFile(join(folder, "ask.partial"), JSON.stringify(request));
  await rename(join(folder, "ask.partial"), join(folder, "ask"));
  const read = () => readFile(join(folder, "answer"), "utf8").catch(() => null);
  await expect.poll(read, { timeout: scaled(60_000) }).not.toBeNull();
  const answer = JSON.parse((await read()) ?? "{}") as {
    ok?: Answer;
    failed?: string;
  };
  if (answer.failed !== undefined)
    throw new Error(`The driver failed: ${answer.failed}`);
  return answer.ok as Answer;
}
const provider = (status: 503 | 403 | null) => ask({ do: "provider", status });
/** What the provider was asked until now: how often, and which of the stories' marks the last request held. */
const asked = () => ask<{ count: number; marks: string[] }>({ do: "asked" });
/** How many runs the task has had. */
async function runs(page: Page, id: string) {
  let [after, count] = [0, 0];
  for (;;) {
    const answer = await page.request.get(
      `/api/v1/conversations/${id}/events?limit=200&after=${String(after)}`,
    );
    expect(answer.status()).toBe(200);
    const read = (await answer.json()) as Frame[] | { items: Frame[] };
    const items = Array.isArray(read) ? read : read.items;
    count += items.filter(({ event }) => event?.type === "run.started").length;
    if (items.length < 200) return count;
    after = items.at(-1)?.seq ?? after;
  }
}
type Frame = { seq: number; event?: { type: string } };
/** Goes back to before the message, and waits until its part is one line. */
async function goBack(page: Page, text: string, left: string) {
  await page
    .getByRole("button", { name: `Go back to before this message: ${text}` })
    .click();
  await dialog(page).getByRole("button", { name: "Go back" }).click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(fold(page)).toContainText(left);
  await expect(status(page)).not.toContainText("Failed");
}
/** Puts a file among the task's uploads, as a person does and as a watcher sees something new. */
async function upload(
  page: Page,
  baseURL: string,
  [id, name, text]: [string, string, string],
) {
  const sent = await page.request.post(
    `/api/v1/conversations/${id}/uploads?name=${name}`,
    {
      headers: { Origin: baseURL, "content-type": "application/octet-stream" },
      data: Buffer.from(text),
    },
  );
  expect(sent.status()).toBe(201);
}

test("WEB-E2E-386 a refused task goes on once it has gone back, and is refused again with the message back", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "Summer fair");
  await say(page, "Plan the summer fair, please.");
  await done(page);
  await say(page, `Write about ${WORD} for the safety page.`);
  await failed(page);
  // Nothing in this one is minded; the one before it still goes along.
  await say(page, "Write the safety page again.");
  await expect(
    page.getByText("Write the safety page again.", { exact: true }),
  ).toBeVisible();
  await expect(
    page.getByRole("button", {
      name: "Go back to before this message: Write the safety page again.",
    }),
  ).toBeVisible({ timeout: afterStart(60_000) });
  await failed(page);
  await capture(page, "going-back-refused");

  await goBack(page, "Write the safety page again.", "2 messages left out");
  await expect(box(page)).toHaveValue("Write the safety page again.");
  await say(page, "Write a short safety page.");
  await expect(page.getByText("The page is written.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await capture(page, "going-back-goes-on");

  // Read again from the server, it is the same, and the task goes on from there.
  await page.reload();
  await expect(fold(page)).toContainText("2 messages left out");
  await say(page, "One more line, please.");
  await expect(page.getByText("The page is written.")).toHaveCount(2, {
    timeout: afterStart(60_000),
  });
  await done(page);

  // Back it really is back: the provider sees the word again.
  await fold(page).getByRole("button", { name: "Bring back" }).click();
  await expect(dialog(page)).toContainText("Bring back a refused message?");
  await dialog(page).getByRole("button", { name: "Bring back" }).click();
  await expect(fold(page)).toHaveCount(0);
  await expect(
    page.getByText(`Write about ${WORD} for the safety page.`),
  ).toBeVisible();
  await say(page, "And now?");
  await failed(page);
});

test("WEB-E2E-387 a file the agent has read is refused: going back leaves its words out, and the file stays", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Notes");
  await say(page, "Look after my notes, please.");
  await done(page);
  await upload(page, baseURL, [id, "note.txt", `Buy ${WORD} on Monday.`]);
  await say(page, "What does the new note say?");
  await failed(page);
  // The person wrote nothing wrong: the page says where it probably is.
  await expect(page.getByText(/had just read .*note\.txt/)).toBeVisible();
  await capture(page, "going-back-just-read");
  await goBack(page, "What does the new note say?", "1 message left out");
  await say(page, "Leave that note alone, and go on.");
  await expect(page.getByText("Done without that note.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  const kept = await page.request.get(
    `/api/v1/conversations/${id}/files/content?path=uploads/note.txt`,
  );
  expect(kept.status()).toBe(200);
  expect(await kept.text()).toContain(WORD);
});

test("WEB-E2E-388 a watcher's report waits behind a refusal, and goes by itself once the task has gone back", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Door");
  await say(page, "Watch the door, please.");
  await done(page);
  await expect(page.getByText("Watching: 1")).toBeVisible();
  await say(page, `Put ${WORD} by the door.`);
  await failed(page);

  const report = page.getByRole("article", { name: "Watcher w1", exact: true });
  await upload(page, baseURL, [id, "door-1.txt", "door-1 rang"]);
  await expect(
    page.getByText(/1 report from this task.s watchers waits/),
  ).toBeVisible({ timeout: scaled(30_000) });
  await expect(
    page.getByRole("button", { name: "Send them now" }),
  ).toBeVisible();
  await expect(report).toHaveCount(0);
  await capture(page, "going-back-report-waits");

  await goBack(page, `Put ${WORD} by the door.`, "1 message left out");
  await expect(report).toContainText("door-1 rang", {
    timeout: scaled(60_000),
  });
  await expect(page.getByText("I heard it.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await expect(page.getByText(/watchers waits?/)).toHaveCount(0);

  // The next one needs nobody.
  await upload(page, baseURL, [id, "door-2.txt", "door-2 rang"]);
  await expect(report).toHaveCount(2, { timeout: scaled(60_000) });
  await done(page);
  await capture(page, "going-back-reports-go");
});

test("WEB-E2E-389 while the provider is away nothing asks it, and one press on Try again asks once", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 600_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Shop");
  await say(page, "Mind the shop, please.");
  await done(page);
  await expect(page.getByText("Watching: 1")).toBeVisible();
  const again = page.getByRole("button", {
    name: "Try again: asks the agent once more",
  });
  await expect(again).toHaveCount(0);
  await provider(503);
  try {
    await say(page, "Anything new?");
    await expect(status(page)).toHaveText(/^Failed/, {
      timeout: scaled(240_000),
    });
    // Said with the tries and with their end.
    await expect(
      page.getByText(/The server is being restarted/).last(),
    ).toBeVisible();
    await expect(again).toBeVisible();
    await capture(page, "try-again-away");
    // Two minutes: nobody asks by itself.
    const [before, had] = [await asked(), await runs(page, id)];
    await page.waitForTimeout(120_000);
    expect((await asked()).count).toBe(before.count);
    expect(await runs(page, id)).toBe(had);

    // The key is refused now: one press is one run, and it fails as well.
    await provider(403);
    await again.click();
    await expect
      .poll(() => runs(page, id), { timeout: scaled(60_000) })
      .toBe(had + 1);
    await expect(
      page.getByText(/This key may not use the model/).last(),
    ).toBeVisible({ timeout: scaled(60_000) });
    await failed(page);
    // Something new for the watcher: its report stands there, without an answer.
    await upload(page, baseURL, [id, "door-1.txt", "door-1 rang"]);
    await expect(
      page.getByRole("article", { name: "Watcher w1", exact: true }),
    ).toContainText("door-1 rang", { timeout: scaled(60_000) });
    await expect
      .poll(() => runs(page, id), { timeout: scaled(60_000) })
      .toBe(had + 2);
    await failed(page);
    await expect(page.getByText("I have caught up.")).toHaveCount(0);
    await capture(page, "try-again-report");
  } finally {
    await provider(null);
  }

  const [quiet, had] = [await asked(), await runs(page, id)];
  await expect(again).toHaveCount(1);
  await again.click();
  await expect(page.getByText("I have caught up.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await expect(again).toHaveCount(0);
  // Longer than the pace of the watcher's reports: no second run comes after it.
  await page.waitForTimeout(15_000);
  expect(await runs(page, id)).toBe(had + 1);
  const now = await asked();
  expect(now.count).toBe(quiet.count + 1);
  expect(now.marks).toContain("door-1 rang");
  await capture(page, "try-again-answered");
});

test("WEB-E2E-390 Continue from here under a good answer: what came after is forgotten, its files stay", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Chores");
  await say(page, "Keep a list of chores, please.");
  await done(page);
  await say(page, "Sweep the yard: write it down.");
  await expect(page.getByText("The list is right.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  expect((await asked()).marks).toContain("Sweep the yard");

  await page
    .getByRole("button", {
      name: "Continue from here: Keep a list of chores, please.",
    })
    .click();
  await expect(dialog(page)).toContainText("Continue from here?");
  await expect(dialog(page)).toContainText("1 file changed since then.");
  await capture(page, "continue-from-here");
  await dialog(page)
    .getByRole("button", { name: "Continue from here" })
    .click();
  await expect(dialog(page)).toHaveCount(0);
  await expect(fold(page)).toContainText("1 message left out");
  await expect(box(page)).toHaveValue("");

  await say(page, "Is the list right?");
  await expect(page.getByText("The list is right.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  expect((await asked()).marks).not.toContain("Sweep the yard");
  const kept = await page.request.get(
    `/api/v1/conversations/${id}/files/content?path=chores.txt`,
  );
  expect(kept.status()).toBe(200);
  expect(await kept.text()).toContain("sweep the yard");
});
