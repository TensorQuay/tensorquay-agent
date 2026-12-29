import { SLOW_RUN } from "./front/slow-run.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

const TEXT =
  "Order 12 oak chairs for the Singapore shop.\nDeliver before Friday.\nSend the bill to the office.";
const PASSWORD = "synthetic-browser-password";
/** An idle page asks the gateway again within 30 s; its session gone, it then goes to sign-in. */
const NOTICED = 45_000;

/** The person's session runs out: the browser's cookie opens nothing any more. Answers the cookie it had. */
async function sessionEnds(page: Page) {
  const cookie = (await page.context().cookies()).find(
    (one) => one.name === "fixture_session",
  );
  if (!cookie) throw new Error("no session to end");
  await page.context().clearCookies({ name: "fixture_session" });
  return cookie;
}

/**
 * The person signs in again on the form the page went to. The fake front keeps tasks by session, the gateway by person,
 * so the new sign-in gets the old session's cookie and the same tasks.
 */
async function signInAgain(
  page: Page,
  cookie: Awaited<ReturnType<typeof sessionEnds>>,
) {
  await page.route("**/api/v1/auth/login", async (route) => {
    const response = await route.fetch();
    await page.context().addCookies([cookie]);
    const headers = response.headers();
    delete headers["set-cookie"];
    await route.fulfill({ response, headers });
  });
  await page.getByLabel("Email").fill("member@example.invalid");
  await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
  await page.getByRole("button", { name: "Sign in" }).click();
}

const LOST = "Your files weren't kept. Attach them again.";
const stored = (page: Page) =>
  page.evaluate(() => sessionStorage.getItem("tensorquay-unsent"));
const message = (page: Page) =>
  page.getByRole("textbox", { name: "Message", exact: true });

/**
 * Presses Send, unless the page noticed the ended session by itself just before: it has left for the sign-in then, with the
 * text kept, and there is nothing to press (on a slow runner, 29 Dec 2026).
 */
async function unlessGone(page: Page, press: Promise<void>) {
  await press.catch((error: unknown) => {
    if (!/\/login\?next=/.test(page.url())) throw error;
  });
}

// WEB-E2E-173: what a person was writing is there again after the page went to sign-in and they signed in.
test.describe("WEB-E2E-173 unsent text survives signing in again", () => {
  test.setTimeout(90_000);

  test("in an open task, with a file attached", async ({ page }) => {
    await signIn(page);
    const task = await createConversation(page);
    await page.goto(task);
    await message(page).fill(TEXT);
    await page
      .locator('input[type="file"]')
      .first()
      .setInputFiles({
        name: "prices.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("oak chair 120\n"),
      });
    const chip = page.getByRole("button", { name: /prices\.txt/ });
    await expect(chip.first()).toBeVisible();

    const cookie = await sessionEnds(page);
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    await signInAgain(page, cookie);
    await expect(page).toHaveURL(new RegExp(`${task}$`));
    await expect(message(page)).toBeEnabled();
    await expect(message(page)).toHaveValue(TEXT);
    // Files aren't kept, and the box says so.
    await expect(chip).toHaveCount(0);
    await expect(page.getByText(LOST)).toBeVisible();
    // Sent, it doesn't come back.
    await message(page).press("Enter");
    await expect(message(page)).toHaveValue("");
    await expect(page.getByText(LOST)).toHaveCount(0);
    await page.reload();
    await expect(message(page)).toBeEnabled();
    await expect(message(page)).toHaveValue("");
    expect(await stored(page)).toBeNull();
  });

  test("on New task", async ({ page }) => {
    await signIn(page);
    await page.goto("/");
    await message(page).fill(TEXT);
    const cookie = await sessionEnds(page);
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    await signInAgain(page, cookie);
    await expect(page).toHaveURL(/:3100\/$/);
    await expect(message(page)).toHaveValue(TEXT);
  });

  test("in a channel", async ({ page }) => {
    await signIn(page);
    const channel = "/channels/0195d8c0-0000-7000-8000-00000000c4a1";
    await page.goto(channel);
    const box = page.locator("textarea.composer-input");
    await box.fill(TEXT);
    const cookie = await sessionEnds(page);
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    await signInAgain(page, cookie);
    await expect(page).toHaveURL(new RegExp(`${channel}$`));
    await expect(box).toHaveValue(TEXT);
  });

  // The session is already gone when the person chooses Send, so the gateway never took the message.
  test("in an open task, sent after the session ended", async ({ page }) => {
    await signIn(page);
    const task = await createConversation(page);
    await page.goto(task);
    await message(page).fill(TEXT);
    const cookie = await sessionEnds(page);
    await unlessGone(page, message(page).press("Enter", { timeout: NOTICED }));
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    await signInAgain(page, cookie);
    await expect(page).toHaveURL(new RegExp(`${task}$`));
    const transcript = page.getByRole("region", {
      name: "Transcript",
      exact: true,
    });
    await expect(transcript).toBeVisible();
    await expect(transcript).not.toContainText("Order 12 oak chairs");
    await expect(message(page)).toHaveValue(TEXT);
  });

  for (const [where, path] of [
    ["on New task", "/"],
    ["in a channel", "/channels/0195d8c0-0000-7000-8000-00000000c4a1"],
  ] as const)
    test(`${where}, sent after the session ended`, async ({ page }) => {
      await signIn(page);
      await page.goto(path);
      const box = page.locator("textarea.composer-input");
      await box.fill(TEXT);
      const cookie = await sessionEnds(page);
      const send = page.getByRole("button", { name: "Send", exact: true });
      await unlessGone(page, send.click({ timeout: NOTICED }));
      await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
      await signInAgain(page, cookie);
      await expect(page).toHaveURL(new RegExp(`:3100${path}$`));
      await expect(box).toHaveValue(TEXT);
    });

  // An upgrade takes the open page's scripts away, or the connection is too slow for them.
  test("when no more scripts can be loaded since the person began to write", async ({
    page,
  }) => {
    await signIn(page);
    await page.goto("/");
    await page.waitForLoadState("networkidle");
    const loaded = page
      .waitForResponse((answer) => answer.url().endsWith(".js"), {
        timeout: 5_000,
      })
      .then((answer) => answer.finished())
      .catch(() => undefined);
    await message(page).fill(TEXT);
    await loaded;
    await page.route("**/*.js", (route) => route.abort());
    const cookie = await sessionEnds(page);
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    await page.unroute("**/*.js");
    await page.reload();
    await signInAgain(page, cookie);
    await expect(message(page)).toHaveValue(TEXT);
  });

  test("in a channel's thread, once the thread is opened again", async ({
    page,
  }) => {
    await signIn(page);
    const channel = "/channels/0195d8c0-0000-7000-8000-00000000c4a1";
    await page.goto(channel);
    const reply = page.getByLabel("Reply in the thread");
    const open = page.getByRole("button", { name: "Reply to #1", exact: true });
    await open.focus();
    await page.keyboard.press("Enter");
    await reply.getByRole("textbox").fill(TEXT);
    const cookie = await sessionEnds(page);
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    await signInAgain(page, cookie);
    await expect(page).toHaveURL(new RegExp(`${channel}$`));
    await open.focus();
    await page.keyboard.press("Enter");
    await expect(reply.getByRole("textbox")).toHaveValue(TEXT);
    // The channel's own box doesn't take it.
    await expect(page.locator("textarea.composer-input").last()).toHaveValue(
      "",
    );
  });

  test("not for another person on the same browser", async ({ page }) => {
    await signIn(page);
    await page.goto("/");
    await message(page).fill(TEXT);
    await sessionEnds(page);
    await expect(page).toHaveURL(/\/login\?next=/, { timeout: NOTICED });
    expect(await stored(page)).toContain("oak chairs");
    await page.getByLabel("Email").fill("colleague@example.invalid");
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Sign in" }).click();
    await expect(page).toHaveURL(/:3100\/$/);
    await expect(message(page)).toBeEnabled();
    expect(await stored(page)).toBeNull();
    await expect(message(page)).toHaveValue("");
  });

  test("not after Sign out", async ({ page }) => {
    await signIn(page);
    await page.goto("/");
    await message(page).fill(TEXT);
    await page.getByRole("button", { name: "Account", exact: true }).click();
    await page.getByRole("menuitem", { name: "Sign out" }).click();
    await expect(page).toHaveURL(/\/login$/);
    expect(await stored(page)).toBeNull();
    await page.getByLabel("Email").fill("member@example.invalid");
    await page.getByLabel("Password", { exact: true }).fill(PASSWORD);
    await page.getByRole("button", { name: "Sign in" }).click();
    await expect(message(page)).toBeEnabled();
    await expect(message(page)).toHaveValue("");
  });
});

// WEB-E2E-191: the gateway ends the open stream with the session, in the middle of a run, and the person touches nothing.
test("WEB-E2E-191 a session that ends in the middle of a run", async ({
  page,
}) => {
  await signIn(page);
  const task = await createConversation(page);
  await page.goto(task);
  await message(page).fill(SLOW_RUN);
  await message(page).press("Enter");
  const transcript = page.getByRole("region", {
    name: "Transcript",
    exact: true,
  });
  await expect(transcript.getByText("I'll create a module")).toBeVisible();
  await message(page).fill(TEXT);
  const answer = transcript.getByRole("heading", {
    name: "A working arithmetic example",
  });
  await expect(answer).toHaveCount(0);

  const cookie = await sessionEnds(page);
  const id = task.split("/").at(-1) ?? "";
  const ended = await page.request.post(
    `/__fake/end-streams?conversation=${id}`,
  );
  expect(ended.status()).toBe(204);
  // The browser opens the ended stream again after about 3 s, and that is refused.
  await expect(page).toHaveURL(/\/login\?next=/, { timeout: 15_000 });
  await signInAgain(page, cookie);
  await expect(page).toHaveURL(new RegExp(`${task}$`));
  await expect(message(page)).toHaveValue(TEXT);
  // The run went on meanwhile.
  await expect(answer).toBeVisible({ timeout: 30_000 });
  await expect(transcript).not.toContainText("Order 12 oak chairs");
});
