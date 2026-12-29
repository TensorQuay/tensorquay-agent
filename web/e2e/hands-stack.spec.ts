import { readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import {
  devices,
  expect,
  test,
  type Locator,
  type Page,
} from "@playwright/test";

import { box, done, mine, say, status, task, working } from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";
import { focused } from "./ux-capture";

// A task with one's hands, on the real stack: by touch alone on a phone, by keyboard alone, and a page that waits for a
// model or a server that says nothing (the function lists of 27 Dec 2026: each had parts on the fake front, none a whole
// task from signing in to the file).
test.skip(
  process.env.TQA_STACK_SUITE !== "hands",
  "Requires the hands stack suite",
);

const EMAIL = "ux@example.invalid";
const password = () => {
  const value = process.env.TQA_STACK_PASSWORD;
  if (!value) throw new Error("The driver must supply the password");
  return value;
};
async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (directory)
    await page.screenshot({ path: join(directory, `${name}.png`) });
}
const files = (page: Page) =>
  page.getByRole("complementary", { name: "Files" });

test("WEB-E2E-365 a whole task by touch alone on a phone: sign in, write, read, open the file, stop, write on", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  // The first person exists; the phone knows nobody.
  await signedIn(page);
  const phone = await browser.newContext({
    ...devices["Pixel 7"],
    baseURL,
    reducedMotion: "reduce",
  });
  const screen = await phone.newPage();
  // Nothing is pressed with a mouse or by a key's name: taps, and letters as a phone's keyboard gives them.
  const type = async (field: Locator, text: string) => {
    await field.tap();
    await expect(field).toBeFocused();
    await screen.keyboard.insertText(text);
  };
  try {
    await screen.goto("/");
    await type(screen.getByLabel("Email", { exact: true }), EMAIL);
    await type(screen.getByLabel("Password", { exact: true }), password());
    await screen.getByRole("button", { name: "Sign in", exact: true }).tap();
    await type(box(screen), "Write my shopping list.");
    await screen.getByRole("button", { name: "Send", exact: true }).tap();
    await expect(screen.getByText("The list is ready.")).toBeVisible({
      timeout: afterStart(60_000),
    });
    await done(screen);
    await capture(screen, "phone-answer");
    // Everything fits the width: nothing has to be pushed sideways.
    const wide = () =>
      screen.evaluate(
        () =>
          document.documentElement.scrollWidth -
          document.documentElement.clientWidth,
      );
    expect(await wide()).toBeLessThanOrEqual(0);

    await screen
      .getByRole("region", { name: "Task header" })
      .getByRole("button", { name: "Files", exact: true })
      .tap();
    await files(screen)
      .getByRole("button", { name: /^list\.md/ })
      .tap();
    await expect(files(screen).getByText("Bread")).toBeVisible();
    await capture(screen, "phone-file");
    expect(await wide()).toBeLessThanOrEqual(0);
    await files(screen).getByRole("button", { name: "Back to the chat" }).tap();
    await expect(files(screen)).toBeHidden();

    await type(box(screen), "And now something long.");
    await screen.getByRole("button", { name: "Send", exact: true }).tap();
    await working(screen);
    // Send and Stop are one button, and the second tap of a double tap on Send stops nothing: a person takes longer.
    await screen.waitForTimeout(1_000);
    await screen.getByRole("button", { name: "Stop", exact: true }).tap();
    await expect(status(screen)).toHaveText(/^Stopped/, {
      timeout: scaled(30_000),
    });
    await type(box(screen), "Go on, please.");
    await screen.getByRole("button", { name: "Send", exact: true }).tap();
    await expect(
      screen.getByText("You stopped me, and I am back."),
    ).toBeVisible({ timeout: scaled(60_000) });
    await done(screen);
    await expect(mine(screen)).toHaveCount(3);

    // The other tasks are behind the menu; a new one is a tap away.
    await screen.getByRole("button", { name: "Open navigation" }).tap();
    await capture(screen, "phone-menu");
    await screen.getByRole("link", { name: "New task" }).tap();
    await expect(box(screen)).toHaveValue("");
    await expect(screen).toHaveURL(/\/$/);
  } finally {
    await phone.close();
  }
});

/** Presses Tab until `target` has the focus, as somebody without a mouse does, and says how far it was. */
async function tabTo(page: Page, target: Locator, most: number) {
  const stops: string[] = [];
  for (let press = 0; press <= most; press += 1) {
    if (
      (await target.count()) === 1 &&
      (await target.evaluate((element) => element === document.activeElement))
    )
      return press;
    await page.keyboard.press("Tab");
    stops.push(await focused(page));
  }
  throw new Error(
    `${target.toString()} not reached within ${String(most)} presses of Tab: ${stops.join(" → ")}`,
  );
}

test("WEB-E2E-366 a whole task by keyboard alone: sign in, write two lines, read, open the file, stop, write on", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const context = await browser.newContext({ baseURL });
  const desk = await context.newPage();
  // The mouse is never touched: a click that slips in fails here.
  await desk.addInitScript(() => {
    addEventListener(
      "pointerdown",
      () => {
        document.documentElement.dataset.mouse = "used";
      },
      true,
    );
  });
  const keys = desk.keyboard;
  const reached: Record<string, number> = {};
  try {
    await desk.goto("/");
    // The start page sends a stranger to the sign-in: Tab begins there.
    await expect(desk.getByLabel("Email", { exact: true })).toBeVisible();
    reached.email = await tabTo(
      desk,
      desk.getByLabel("Email", { exact: true }),
      10,
    );
    await keys.type(EMAIL);
    reached.password = await tabTo(
      desk,
      desk.getByLabel("Password", { exact: true }),
      5,
    );
    await keys.type(password());
    await keys.press("Enter");
    // The box has the focus by itself: the first thing one does here is write.
    await expect(box(desk)).toBeFocused();
    await keys.type("Only with the keyboard, please.");
    await keys.press("Shift+Enter");
    await keys.type("This is a second line.");
    await keys.press("Enter");
    await expect(desk.getByText("The plan is written.")).toBeVisible({
      timeout: afterStart(60_000),
    });
    await done(desk);
    await expect(mine(desk).first()).toContainText("This is a second line.");

    const toggle = desk
      .getByRole("region", { name: "Task header" })
      .getByRole("button", { name: "Files", exact: true });
    reached.files = await tabTo(desk, toggle, 40);
    await keys.press("Enter");
    const plan = files(desk).getByRole("button", { name: /^plan\.md/ });
    await expect(plan).toBeVisible();
    reached.file = await tabTo(desk, plan, 40);
    await keys.press("Enter");
    await expect(files(desk).getByText("Three steps.")).toBeVisible();
    // Where one is can be seen all the time.
    const ring = await desk.evaluate(() => {
      const at = document.activeElement;
      return at === null || at === document.body
        ? "nothing has the focus"
        : getComputedStyle(at).outlineStyle;
    });
    expect(ring).not.toBe("nothing has the focus");
    await capture(desk, "keyboard-file");

    reached.box = await tabTo(desk, box(desk), 60);
    await keys.type("And now something long.");
    await keys.press("Enter");
    await working(desk);
    reached.stop = await tabTo(
      desk,
      desk.getByRole("button", { name: "Stop", exact: true }),
      60,
    );
    await keys.press("Enter");
    await expect(status(desk)).toHaveText(/^Stopped/, {
      timeout: scaled(30_000),
    });
    reached.again = await tabTo(desk, box(desk), 60);
    await keys.type("Go on, please.");
    await keys.press("Enter");
    await expect(desk.getByText("I read both lines.")).toBeVisible({
      timeout: scaled(60_000),
    });
    expect(
      await desk.evaluate(() => document.documentElement.dataset.mouse ?? ""),
    ).toBe("");
    console.log(
      `MEASURE WEB-E2E-366 presses of Tab: ${JSON.stringify(reached)}`,
    );
  } finally {
    await context.close();
  }
});

test("WEB-E2E-367 the marks in the list come and go by themselves: working, failed, and none once it is done", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const list = await page.context().newPage();
  await list.goto("/workspaces");
  const row = (name: string) =>
    list
      .getByRole("complementary", { name: "Sidebar" })
      .getByRole("link", { name: new RegExp(`^${name}`) });
  await task(page, baseURL, "Slow one");
  await say(page, "Take your time.");
  // The model says nothing for a while, and the page says what it waits for.
  await expect(
    page.getByText(/^Waiting for the model to start answering…/).first(),
  ).toBeVisible({ timeout: afterStart(20_000) });
  // Nothing is pressed or loaded again on the list's page, which asks for news twice a minute while nothing works.
  await expect(row("Slow one")).toHaveAccessibleName(/working/i, {
    timeout: afterStart(40_000),
  });
  await capture(list, "marks-working");
  await done(page);
  await expect(page.getByText("I took my time.")).toBeVisible();
  await expect(
    page.getByText(/^Waiting for the model to start answering…/),
  ).toHaveCount(0);
  await expect(row("Slow one")).toHaveAccessibleName("Slow one", {
    timeout: scaled(20_000),
  });
  await task(page, baseURL, "Broken one");
  await say(page, "Fail this one.");
  await expect(status(page)).toHaveText(/^Failed/, {
    timeout: afterStart(60_000),
  });
  await expect(row("Broken one")).toHaveAccessibleName(/failed/i, {
    timeout: scaled(45_000),
  });
  await capture(list, "marks-failed");
});

/** Asks the driver (demo_hands.Freezer) to pause the gateway or let it go on, and waits until it has. */
async function gateway(word: "pause" | "unpause") {
  const folder = process.env.TQA_HANDS_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_HANDS_MARKERS");
  const read = (name: string) =>
    readFile(join(folder, name), "utf8").catch(() => null);
  await rm(join(folder, `frozen-${word}`), { force: true });
  await writeFile(join(folder, `${word}.partial`), "now");
  await rename(join(folder, `${word}.partial`), join(folder, word));
  await expect
    .poll(
      async () => {
        const failed = await read("freeze-failed");
        if (failed) throw new Error(`The driver failed: ${failed}`);
        return read(`frozen-${word}`);
      },
      { timeout: scaled(60_000) },
    )
    .toBe("ok");
}

test("WEB-E2E-368 a server that hangs is said within seconds, the text stays, and all goes on by itself", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "Hangs");
  await say(page, "Hold while the server hangs.");
  await working(page);
  const [half, rest] = ["Half a sen", "tence, and the rest."];
  await box(page).pressSequentially(half);
  await gateway("pause");
  const notice = page
    .getByRole("alert")
    .filter({ hasText: "The server hasn’t answered for a while." });
  await expect(notice).toBeVisible({ timeout: scaled(30_000) });
  await expect(
    notice.getByRole("button", { name: "Reload the page", exact: true }),
  ).toBeVisible();
  await expect(box(page)).toHaveValue(half);
  await capture(page, "server-hangs");
  // Longer than the model takes: its answer comes while nobody can see it.
  await page.waitForTimeout(25_000);
  await gateway("unpause");
  await expect(notice).toHaveCount(0, { timeout: scaled(60_000) });
  await expect(
    page.getByText("I answered while nobody could see it."),
  ).toHaveCount(1, { timeout: scaled(90_000) });
  await done(page);
  await expect(box(page)).toHaveValue(half);
  await box(page).press("End");
  await box(page).pressSequentially(rest);
  await box(page).press("Enter");
  await expect(page.getByText("The half sentence arrived whole.")).toHaveCount(
    1,
    { timeout: scaled(60_000) },
  );
  await expect(mine(page).last()).toContainText(half + rest);
  await done(page);
});
