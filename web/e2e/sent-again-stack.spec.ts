import { expect, test, type Page } from "@playwright/test";

import {
  clearTasks,
  holdSlot,
  OWN_LIMIT,
  queueCapture,
  release,
  stop,
} from "./queue-stack";
import { afterStart, budget } from "./stack-start";
import { signedIn } from "./ux/flow";

// WEB-E2E-377 (found by a reading on 28 Dec 2026): a message whose answer was cut had arrived and waited for a place. Its
// person cancelled it and sent the same words again: the gateway answers the used-up key with the cancelled message, and
// the page took that for its own message's acceptance, emptied the box, and nothing ever went out. On the real gateway,
// with the queue suite's one slot; the cut is the browser's own, after the gateway has answered, until the page gives up.
// The session is the suite's, as in send-now-stack: with their own sign-ins the suite went past ten a minute (429).

test.skip(
  !process.env.TQA_STACK_URL,
  "Requires the owned one-slot admission stack",
);
test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ browser, baseURL }) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const page = await browser.newPage({ baseURL });
  try {
    await signedIn(page);
  } finally {
    await page.close();
  }
});

type Sent = { key: string | undefined; status: string | undefined };

/** What the page sends from now on, as the gateway answers it. While the line is cut, no answer reaches the page. */
async function cutLine(page: Page) {
  const line = { cut: true, before: [] as Sent[], after: [] as Sent[] };
  await page.route(/\/conversations\/[^/]+\/messages$/, async (route) => {
    if (route.request().method() !== "POST") return route.continue();
    const { cut } = line;
    const response = await route.fetch();
    expect(response.status()).toBe(202);
    line[cut ? "before" : "after"].push({
      key: route.request().headers()["idempotency-key"],
      status: response.headers()["x-tqa-execution-status"],
    });
    return cut ? route.abort("connectionreset") : route.fulfill({ response });
  });
  return line;
}

/** The used-up key once more, then one new message, which the gateway keeps. */
async function sentAnew({
  before,
  after,
}: Awaited<ReturnType<typeof cutLine>>) {
  await expect.poll(() => after.length).toBe(2);
  expect(after.map(({ status }) => status)).toEqual(["cancelled", "queued"]);
  const keys = new Set(before.map(({ key }) => key));
  expect(keys.size).toBe(1);
  expect(keys).toContain(after[0]?.key);
  expect(after[1]?.key).toBeTruthy();
  expect(keys).not.toContain(after[1]?.key);
}

const box = (page: Page) => page.getByRole("textbox", { name: "Message" });
const status = (page: Page) => page.getByLabel("Run status");
const cancel = (page: Page) =>
  page.getByRole("button", { name: "Cancel this message" });
const own = (page: Page, text: string) =>
  page.getByRole("article", { name: "Your message" }).filter({ hasText: text });
const ANSWER = "The queued task ran once the slot was free.";

test("WEB-E2E-377 a cancelled message sent again goes out, from the task's box", async ({
  page,
  context,
}) => {
  test.setTimeout(budget(3, 120_000));
  await signedIn(page);
  await clearTasks(page);
  const words = "Wait for a free slot: order the chairs.";
  const blocker = await context.newPage();
  try {
    await page.goto("/");
    await box(page).fill("Wait for a free slot: the first turn.");
    await box(page).press("Enter");
    await expect(status(page)).toHaveText(/^Done/, {
      timeout: afterStart(60_000),
    });
    await blocker.goto("/");
    await holdSlot(blocker);

    const line = await cutLine(page);
    await box(page).fill(words);
    await box(page).press("Enter");
    // The page asks a few times and gives up: it can't know that it arrived. The gateway's list shows it waiting, and the
    // person takes it back.
    await expect(
      page.getByRole("button", { name: "Retry message" }),
    ).toBeVisible();
    await cancel(page).click();
    await expect(cancel(page)).toHaveCount(0);
    await expect(box(page)).toHaveValue(words);
    await queueCapture(page, "sent-again-1-cancelled");

    line.cut = false;
    await box(page).press("Enter");
    await sentAnew(line);
    await expect(status(page)).toHaveText(OWN_LIMIT);
    await expect(own(page, words)).toHaveCount(1);
    await expect(box(page)).toHaveValue("");
    await queueCapture(page, "sent-again-2-waits");

    await stop(blocker);
    await expect(page.getByText(ANSWER)).toHaveCount(2, {
      timeout: afterStart(60_000),
    });
    await expect(status(page)).toHaveText(/^Done/);
    await page.reload();
    await expect(own(page, words)).toHaveCount(1);
    await expect(page.getByText(ANSWER)).toHaveCount(2);
  } finally {
    await release(blocker);
    await blocker.close();
    await clearTasks(page);
  }
});

test("WEB-E2E-377 and a new task's first message, cancelled in another tab", async ({
  page,
  context,
}) => {
  test.setTimeout(budget(2, 120_000));
  await signedIn(page);
  await clearTasks(page);
  const words = "Wait for a free slot: order the tables.";
  const blocker = await context.newPage();
  const other = await context.newPage();
  try {
    await blocker.goto("/");
    const holder = await holdSlot(blocker);

    await page.goto("/");
    const line = await cutLine(page);
    await box(page).fill(words);
    await box(page).press("Enter");
    const retry = page.getByRole("button", { name: "Retry message" });
    await expect(retry).toBeVisible();
    await expect(page).toHaveURL(/\/$/);

    // The task is there already, with the message waiting in it.
    const listed = await page.request.get("/api/v1/conversations?limit=100");
    const { items } = (await listed.json()) as { items: { id: string }[] };
    const task = items.find(({ id }) => id !== holder)?.id ?? "";
    await other.goto(`/c/${task}`);
    await expect(status(other)).toHaveText(OWN_LIMIT);
    await cancel(other).click();
    await expect(cancel(other)).toHaveCount(0);

    line.cut = false;
    await retry.click();
    await sentAnew(line);
    await expect(page).toHaveURL(new RegExp(`/c/${task}$`));
    await expect(status(page)).toHaveText(OWN_LIMIT);
    await expect(own(page, words)).toHaveCount(1);
    await queueCapture(page, "sent-again-3-new-task");

    await stop(blocker);
    await expect(page.getByText(ANSWER)).toHaveCount(1, {
      timeout: afterStart(60_000),
    });
    await expect(status(page)).toHaveText(/^Done/);
  } finally {
    await release(blocker);
    await blocker.close();
    await other.close();
    await clearTasks(page);
  }
});
