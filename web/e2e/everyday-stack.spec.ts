import { createHash, randomBytes } from "node:crypto";

import { expect, test, type Page } from "@playwright/test";

import {
  box,
  done,
  fates,
  keep,
  limit,
  mine,
  MICROVM,
  notSent,
  say,
  status,
  task,
  taskOf,
  waiting,
  working,
} from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Everyday life with a task on the real stack, first part: what a person sends, takes back and leaves. Each story had
// only the fake front's or the server's own test (the function lists of 27 Dec 2026).
test.skip(
  process.env.TQA_STACK_SUITE !== "everyday",
  "Requires the everyday stack suite",
);

const MEMBER = "colleague@example.invalid";

test("WEB-E2E-293 messages that wait go by themselves when the run ends, and another browser sees them wait", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(2, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Two messages wait");
  await keep("waiting", id);
  await say(page, "Work while I write more.");
  await working(page);
  const [one, two] = ["List the changes.", "And say who made them."];
  for (const text of [one, two]) {
    await say(page, text);
    await expect(waiting(page)).toContainText(text);
  }

  // The same person in another browser: both wait there too, before anything is sent.
  const elsewhere = await browser.newContext({
    baseURL,
    storageState: await page.context().storageState(),
  });
  // Another person: a task is its owner's alone (docs/user-guide/sharing.md).
  const stranger = await browser.newContext({ baseURL });
  try {
    const other = await elsewhere.newPage();
    await other.goto(`/c/${id}`);
    await expect(waiting(other).getByRole("listitem")).toHaveCount(2);
    await expect(waiting(other)).toContainText(one);
    await expect(waiting(other)).toContainText(two);

    const invited = await page.request.post("/api/v1/invitations", {
      headers: { Origin: baseURL },
      data: { email: MEMBER, role: "member" },
    });
    expect(invited.status()).toBe(201);
    const { token } = (await invited.json()) as { token: string };
    const joined = await stranger.request.post("/api/v1/invitations/accept", {
      headers: { Origin: baseURL },
      data: { token, password: `synthetic-colleague-${String(Date.now())}` },
    });
    expect(joined.ok()).toBe(true);
    const asked = await stranger.request.get(
      `/api/v1/conversations/${id}/messages/queued`,
    );
    expect(asked.status()).toBe(403);

    // Nobody presses anything: the run ends well and both go, as one message.
    for (const tab of [page, other]) {
      await expect(
        tab.getByText("Both waiting messages reached the agent."),
      ).toBeVisible({ timeout: afterStart(60_000) });
      await expect(tab.getByText("The first answer is ready.")).toBeVisible();
      await expect(waiting(tab)).toHaveCount(0);
      await expect(mine(tab)).toHaveCount(2);
      await expect(mine(tab).last()).toContainText(one);
      await expect(mine(tab).last()).toContainText(two);
      await done(tab);
    }
  } finally {
    await stranger.close();
    await elsewhere.close();
  }
  expect(await fates(page, id)).toEqual(["sent", "sent"]);
  await page.reload();
  await expect(mine(page)).toHaveCount(2);
});

test("WEB-E2E-294 a run that fails sends no waiting message, and Send again sends it", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "A run that fails");
  await keep("failed", id);
  await say(page, "Break off while I write more.");
  await working(page);
  const text = "Then write the summary.";
  await say(page, text);
  await expect(waiting(page)).toContainText(text);

  // As docs/user-guide/tasks.md says: a waiting message isn't sent, and the page says so with the two ways on.
  await expect(status(page)).toHaveText(/^Failed/, {
    timeout: afterStart(60_000),
  });
  const line = notSent(page).getByRole("listitem");
  await expect(line).toContainText(`Not sent, because the run failed: ${text}`);
  await expect(line.getByRole("button", { name: "Dismiss" })).toBeVisible();
  await expect(mine(page)).toHaveCount(1);
  // It is there after a reload as well, until the person decides.
  await page.reload();
  await expect(line).toHaveCount(1);

  await line.getByRole("button", { name: "Send again" }).click();
  await expect(
    page.getByText("The message sent again reached the agent."),
  ).toBeVisible({ timeout: afterStart(60_000) });
  await done(page);
  await expect(line).toHaveCount(0);
  await expect(mine(page)).toHaveCount(2);
  await expect(mine(page).last()).toContainText(text);
  await page.reload();
  await expect(mine(page)).toHaveCount(2);
  await expect(line).toHaveCount(0);
});

const BACK = "Take this one back.";
/** The message was taken back: it is nowhere, the box is free, and the gateway sent nothing. */
async function takenBack(page: Page, id: string) {
  await expect(mine(page)).toHaveCount(0);
  await expect(box(page)).toBeEnabled();
  expect(await fates(page, id)).not.toContain("sent");
  await page.reload();
  await expect(box(page)).toBeEnabled();
  await expect(mine(page)).toHaveCount(0);
}

test("WEB-E2E-295 Cancel takes back a message that waits for a free place, also after a reload", async ({
  page,
  context,
  baseURL,
}) => {
  test.setTimeout(budget(2, 120_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const reset = await limit(page, baseURL, "admission.per_user", 1);
  const holder = await context.newPage();
  try {
    await task(holder, baseURL, "Holds the only place");
    await say(holder, "Hold the only place.");
    await working(holder);
    await page.goto("/");
    await say(page, BACK);
    await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
    const id = taskOf(page);
    await expect(status(page)).toHaveText(/^Waiting for one of your own tasks/);
    await page.reload();
    await expect(mine(page)).toHaveText(new RegExp(BACK));
    await page.getByRole("button", { name: "Cancel this message" }).click();
    await takenBack(page, id);

    // The place comes free: the message that was taken back still doesn't go.
    await holder.getByRole("button", { name: "Stop", exact: true }).click();
    await expect(status(holder)).toHaveText(/^Stopped/);
    await page.waitForTimeout(5_000);
    await takenBack(page, id);
    await expect(page.getByText("This answer must never come.")).toHaveCount(0);
  } finally {
    // A holder left running would keep its place for ten minutes.
    const stop = holder.getByRole("button", { name: "Stop", exact: true });
    if (await stop.isVisible()) await stop.click();
    await holder.close();
    await reset();
  }
});

test("WEB-E2E-295 Cancel takes the first message back while the microVM starts", async ({
  page,
}) => {
  test.skip(!MICROVM, "In Docker a start is over before a person can look");
  test.setTimeout(budget(1, 120_000));
  await signedIn(page);
  await page.goto("/");
  await say(page, BACK);
  await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
  const id = taskOf(page);
  await expect(mine(page)).toContainText("Starting…");
  // Nobody has it before the environment stands (GW-I-595; until 18.7.0 there was no Cancel from here on).
  await page.getByRole("button", { name: "Cancel this message" }).click();
  await expect(mine(page)).toHaveCount(0);
  await expect(box(page)).toHaveValue(BACK);
  // Its microVM comes up all the same: nothing says "Starting…" for ever, and no answer comes.
  await expect
    .poll(
      async () => {
        const listed = await page.request.get("/api/v1/admin/sandboxes");
        const { items } = (await listed.json()) as {
          items: { conversation_id: string; state: string }[];
        };
        return items.find((item) => item.conversation_id === id)?.state;
      },
      { timeout: afterStart(30_000) },
    )
    .toBe("idle");
  await page.waitForTimeout(3_000);
  await expect(page.getByText(/Starting…|Sending…/)).toHaveCount(0);
  await expect(page.getByText("This answer must never come.")).toHaveCount(0);
  await expect(box(page)).toHaveValue(BACK);
  await takenBack(page, id);
});

const LEFT = "Order 12 oak chairs.";
const ways: Record<string, (page: Page) => Promise<unknown>> = {
  "New task": (page) =>
    page.getByRole("link", { name: "New task" }).first().click(),
  "a reload": (page) => page.reload(),
  "a closed tab": (page) => page.close(),
};
// WEB-E2E-186 has these on the fake front, which only imitates how the gateway drops a request its sender has left.
// Safari limits such requests in its own way: run this one with TQA_STACK_BROWSER=webkit as well.
for (const press of ["message", "Stop", "Stop and send now"])
  test(`WEB-E2E-296 ${press}: the page is left at once, and it still goes through`, async ({
    page,
    context,
    baseURL,
  }) => {
    test.setTimeout(budget(6, 120_000));
    if (!baseURL) throw new Error("The driver must supply the stack origin");
    await signedIn(page);
    for (const [way, leave] of Object.entries(ways))
      await test.step(`${press}, left by ${way}`, async () => {
        const tab = await context.newPage();
        const id = await task(tab, baseURL, `${press}, ${way}`);
        if (press === "message") {
          await box(tab).fill("Answer me when I have gone.");
          await box(tab).press("Enter");
        } else {
          await say(tab, "Hold until I leave.");
          await working(tab);
          if (press !== "Stop") {
            await say(tab, LEFT);
            await expect(waiting(tab)).toContainText(LEFT);
          }
          await tab.getByRole("button", { name: press, exact: true }).click();
        }
        // Nothing is waited for between the press and the leaving: that is the case.
        await leave(tab);
        if (!tab.isClosed()) await tab.close();

        await page.goto(`/c/${id}`);
        if (press === "Stop")
          await expect(status(page)).toHaveText(/^Stopped/, {
            timeout: scaled(60_000),
          });
        else {
          await done(page);
          await expect(
            page.getByText(
              press === "message"
                ? "You had gone, and here is the answer."
                : "What you sent as you left reached the agent.",
            ),
          ).toHaveCount(1);
        }
        await expect(mine(page)).toHaveCount(
          press === "Stop and send now" ? 2 : 1,
        );
        await expect(box(page)).toHaveValue("");
      });
  });

test("WEB-E2E-297 New task takes three files at once, one of 24 MB and one empty, and keeps every byte", async ({
  page,
}) => {
  test.setTimeout(budget(1, 180_000));
  await signedIn(page);
  await page.goto("/");
  const files = [
    {
      name: "prices.csv",
      mimeType: "text/csv",
      buffer: Buffer.from("chair,120\n"),
    },
    {
      name: "video.bin",
      mimeType: "application/octet-stream",
      buffer: randomBytes(24 * 1024 * 1024),
    },
    { name: "empty.txt", mimeType: "text/plain", buffer: Buffer.alloc(0) },
  ];
  await page.getByLabel("Choose files to attach").setInputFiles(files);
  for (const { name } of files)
    await expect(page.getByText(name).first()).toBeVisible();
  await say(page, "Look at my three files.");
  await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/, {
    timeout: afterStart(120_000),
  });
  await expect(page.getByText("All three files are here.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);
  for (const { name } of files) await expect(mine(page)).toContainText(name);
  const sum = (bytes: Buffer) =>
    createHash("sha256").update(bytes).digest("hex");
  for (const { name, buffer } of files) {
    const got = await page.request.get(
      `/api/v1/conversations/${taskOf(page)}/files/download?path=uploads/${name}`,
    );
    expect(got.status(), name).toBe(200);
    const bytes = await got.body();
    expect(bytes.length, name).toBe(buffer.length);
    expect(sum(bytes), name).toBe(sum(buffer));
  }
});
