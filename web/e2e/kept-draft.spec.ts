import { PRICING } from "./channel-page";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

const TEXT =
  "Order 12 oak chairs for the Singapore shop.\nDeliver before Friday.";
const message = (page: Page) =>
  page.getByRole("textbox", { name: "Message", exact: true });
const stored = (page: Page) =>
  page.evaluate(() => sessionStorage.getItem("tensorquay-unsent"));
/** To another page inside the app, as a click on a link of it does. */
async function newTask(page: Page) {
  if (page.viewportSize()?.width === 320)
    await page.getByRole("button", { name: "Open navigation" }).click();
  await page.getByRole("link", { name: "New task" }).first().click();
  await expect(page).toHaveURL(/\/$/);
  await expect(message(page)).toBeEnabled();
}

// WEB-E2E-184: what a person wrote and hasn't sent is there again when they come back to it, in the same tab (found
// on 16 Dec 2026: another task and back, the browser's Back and a reload each emptied the box without a word).
for (const width of [320, 1280])
  test.describe(`WEB-E2E-184 a text stays until it is sent (${String(width)} px)`, () => {
    test.use({ viewport: { width, height: 800 } });

    test("in a task: New task and Back, a reload, and not once it was sent", async ({
      page,
    }) => {
      await signIn(page);
      const task = await createConversation(page);
      await page.goto(task);
      await message(page).fill(TEXT);
      await newTask(page);
      await expect(message(page)).toHaveValue("");
      await message(page).fill("Another task.");
      await page.goBack();
      await expect(page).toHaveURL(new RegExp(`${task}$`));
      await expect(message(page)).toHaveValue(TEXT);
      await page.reload();
      await expect(message(page)).toHaveValue(TEXT);
      await newTask(page);
      await expect(message(page)).toHaveValue("Another task.");
      await page.goto(task);
      await expect(message(page)).toHaveValue(TEXT);

      await message(page).press("Enter");
      await expect(message(page)).toHaveValue("");
      await page.reload();
      await expect(
        page.getByText("Order 12 oak chairs for the Singapore shop."),
      ).toBeVisible();
      await expect(message(page)).toBeEnabled();
      await expect(message(page)).toHaveValue("");
      expect(await stored(page)).not.toContain("oak chairs");
    });

    // Found by reading on 27 Dec 2026: a paste over one message's limit was gone after a reload, without a word.
    test("WEB-E2E-315 a paste too long to send is there after a reload", async ({
      page,
    }) => {
      // fill() alone took 13 to 29 s on GitHub's machines, and once over 30 s (1 Jan 2027). It is slow in a bare text
      // box too, where a person's paste of the same text takes under 0.1 s.
      test.setTimeout(90_000);
      const paste = `${TEXT}\n`.repeat(2_000);
      expect(paste.length).toBeGreaterThan(64 * 1024);
      await signIn(page);
      const task = await createConversation(page);
      await page.goto(task);
      await message(page).fill(paste);
      await page.reload();
      await expect(message(page)).toBeEnabled();
      await expect
        .poll(async () => (await message(page).inputValue()) === paste)
        .toBe(true);
    });

    // Found on 19 Dec 2026 on the real stack: the page that started the task still held its first message as on its way,
    // so the box didn't take its text back, and never asked again.
    test("in a task started in this window: New task and Back", async ({
      page,
    }) => {
      await signIn(page);
      await page.goto("/");
      await message(page).fill("Keep our orders.");
      await message(page).press("Enter");
      await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
      const task = new URL(page.url()).pathname;
      await expect(
        page.getByRole("button", { name: /^Worked for / }),
      ).toBeVisible();
      await message(page).fill(TEXT);
      await newTask(page);
      await page.goBack();
      await expect(page).toHaveURL(new RegExp(`${task}$`));
      await expect(message(page)).toHaveValue(TEXT);
    });

    // Found on 19 Dec 2026: on a phone that showed another app while the photo went up, the message that had gone stood
    // in the task's box again, after another page and Back or a reload.
    test("a first message that has gone isn't a draft, after another app while its photo went up", async ({
      page,
    }) => {
      await signIn(page);
      await page.goto("/");
      let go = () => {};
      const held = new Promise<void>((done) => {
        go = done;
      });
      await page.route(/\/uploads(\?|$)/, async (route) => {
        await held;
        await route.continue();
      });
      const look = (state: DocumentVisibilityState) =>
        page.evaluate((now) => {
          Object.defineProperty(document, "visibilityState", {
            configurable: true,
            get: () => now,
          });
          document.dispatchEvent(new Event("visibilitychange"));
        }, state);
      await page.getByLabel("Choose files to attach").setInputFiles([
        {
          name: "shelf.csv",
          mimeType: "text/csv",
          buffer: Buffer.from("chairs,12\n"),
        },
      ]);
      await message(page).fill(TEXT);
      const up = page.waitForRequest(/\/uploads(\?|$)/);
      await message(page).press("Enter");
      await up;
      await look("hidden");
      await expect.poll(() => stored(page)).toContain("oak chairs");
      go();
      await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
      const task = new URL(page.url()).pathname;
      await expect(
        page.getByRole("button", { name: /^Worked for / }),
      ).toBeVisible();
      await look("visible");
      await expect(message(page)).toHaveValue("");
      expect((await stored(page)) ?? "").not.toContain("oak chairs");
      await newTask(page);
      await page.goBack();
      await expect(page).toHaveURL(new RegExp(`${task}$`));
      await expect(message(page)).toBeEnabled();
      await expect(message(page)).toHaveValue("");
      await page.reload();
      await expect(page.getByText("Deliver before Friday.")).toHaveCount(1);
      await expect(message(page)).toBeEnabled();
      await expect(message(page)).toHaveValue("");
    });

    test("a reload right after Enter shows the text once, in the task", async ({
      page,
    }) => {
      await signIn(page);
      await page.goto(await createConversation(page));
      await message(page).fill(TEXT);
      const asked = page.waitForRequest(
        (one) => one.method() === "POST" && one.url().endsWith("/messages"),
      );
      await message(page).press("Enter");
      await asked;
      await page.reload();
      await expect(message(page)).toBeEnabled();
      await expect(page.getByText("Deliver before Friday.")).toHaveCount(1);
      await expect(message(page)).toHaveValue("");
    });

    test("in a channel", async ({ page }) => {
      await signIn(page);
      await page.goto(PRICING);
      const post = page.getByLabel("Post to the channel").getByRole("textbox");
      await post.fill(TEXT);
      await newTask(page);
      await page.goBack();
      await expect(post).toHaveValue(TEXT);
      await page.reload();
      await expect(post).toHaveValue(TEXT);
    });
  });

test("WEB-E2E-184 New task pressed on New task starts over, also after a reload", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/");
  await message(page).fill(TEXT);
  await page.reload();
  await expect(message(page)).toHaveValue(TEXT);
  await newTask(page);
  await expect(message(page)).toHaveValue("");
  await page.reload();
  await expect(message(page)).toBeFocused();
  await expect(message(page)).toHaveValue("");
});

test("WEB-E2E-184 two windows keep their own text, and a deleted task keeps none", async ({
  page,
  context,
}) => {
  await signIn(page);
  const task = await createConversation(page);
  await page.goto(task);
  const other = await context.newPage();
  await other.goto(task);
  await message(page).fill(TEXT);
  await message(other).fill("Only here.");
  await page.reload();
  await other.reload();
  await expect(message(page)).toHaveValue(TEXT);
  await expect(message(other)).toHaveValue("Only here.");

  // The header's own menu holds Delete on a phone's width.
  await page.setViewportSize({ width: 320, height: 800 });
  await page.getByRole("button", { name: /^More actions for/ }).click();
  await page.getByRole("menuitem", { name: "Delete task" }).click();
  await page
    .getByRole("dialog")
    .getByRole("button", { name: "Delete task" })
    .click();
  await expect(page).toHaveURL(/\/$/);
  await expect(message(page)).toBeEnabled();
  expect(await stored(page)).toBeNull();
});
