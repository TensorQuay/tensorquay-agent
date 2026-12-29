import { readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import {
  box,
  done,
  keep,
  mine,
  MICROVM,
  say,
  status,
  task,
  working,
} from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Everyday life with a task on the real stack, second part: what goes wrong around a person, and the way out.
test.skip(
  process.env.TQA_STACK_SUITE !== "everyday",
  "Requires the everyday stack suite",
);

/** Changes the password as a person does, on their account page. */
async function changePassword(page: Page, from: string, to: string) {
  await page.goto("/settings/account");
  await page.getByLabel("Current password", { exact: true }).fill(from);
  await page.getByLabel("New password", { exact: true }).fill(to);
  await page.getByLabel("Confirm new password", { exact: true }).fill(to);
  await page.getByRole("button", { name: "Change password" }).click();
  await expect(
    page.getByText(
      "Your password was changed. You’re signed out everywhere else.",
    ),
  ).toBeVisible();
}
async function signInAs(page: Page, email: string, password: string) {
  await page.getByLabel("Email", { exact: true }).fill(email);
  await page.getByLabel("Password", { exact: true }).fill(password);
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
}

test("WEB-E2E-298 signed out while writing, by a password changed in another browser: the text is there after signing in", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  // A person of their own: the suite's administrator keeps the password the other cases sign in with.
  const email = "writer@example.invalid";
  const [before, after] = ["one", "two"].map(
    (word) => `synthetic-writer-${word}-${String(Date.now())}`,
  ) as [string, string];
  const invited = await page.request.post("/api/v1/invitations", {
    headers: { Origin: baseURL },
    data: { email, role: "member" },
  });
  expect(invited.status()).toBe(201);
  const { token } = (await invited.json()) as { token: string };
  const here = await browser.newContext({ baseURL });
  const there = await browser.newContext({ baseURL });
  try {
    const writer = await here.newPage();
    const joined = await writer.request.post("/api/v1/invitations/accept", {
      headers: { Origin: baseURL },
      data: { token, password: before },
    });
    expect(joined.ok()).toBe(true);
    const id = await task(writer, baseURL, "Kept text");
    await say(writer, "Keep what I write.");
    await done(writer);
    const text = "Order 12 oak chairs.\nDeliver before Friday.";
    await box(writer).fill(text);

    const other = await there.newPage();
    await other.goto("/login");
    await signInAs(other, email, before);
    await expect(box(other)).toBeVisible();
    await changePassword(other, before, after);

    // Nobody touches the page the person writes on: it finds out by itself and asks for the new password.
    await expect(writer).toHaveURL(/\/login\?next=/, {
      timeout: scaled(60_000),
    });
    await signInAs(writer, email, after);
    await expect(writer).toHaveURL(new RegExp(`/c/${id}$`));
    await expect(box(writer)).toHaveValue(text);
    await box(writer).press("Enter");
    await expect(
      writer.getByText("The text you kept arrived too."),
    ).toBeVisible({ timeout: afterStart(60_000) });
    await expect(mine(writer)).toHaveCount(2);
    await expect(box(writer)).toHaveValue("");
    // The browser that changed the password is still signed in.
    expect((await other.request.get("/api/v1/auth/me")).status()).toBe(200);
  } finally {
    await here.close();
    await there.close();
  }
});

/**
 * Asks the driver (demo_everyday.FiveStops) to end the task's environment, and waits until it is gone; with
 * "replacement", the one that comes after it as well, as it starts.
 */
async function stopEnvironment(id: string, also?: "replacement") {
  const folder = process.env.TQA_EVERYDAY_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_EVERYDAY_MARKERS");
  const read = (name: string) =>
    readFile(join(folder, name), "utf8").catch(() => null);
  await rm(join(folder, "killed"), { force: true });
  // Whole or not at all: the driver reads the request once it exists.
  await writeFile(
    join(folder, "kill-wanted.partial"),
    also ? `${id} ${also}` : id,
  );
  await rename(
    join(folder, "kill-wanted.partial"),
    join(folder, "kill-wanted"),
  );
  await expect
    .poll(
      async () => {
        const failed = await read("kill-failed");
        if (failed) throw new Error(`The driver failed: ${failed}`);
        return (await read("killed")) !== null;
      },
      { timeout: scaled(60_000) },
    )
    .toBe(true);
}

/** From now on the page keeps every wording its header paints: one may stand for less than expect() waits between looks. */
async function keepStatusWords(page: Page) {
  await page.evaluate(() => {
    const words = new Set<string>();
    Object.assign(window, { __statusWords: words });
    const look = () => {
      const now = document.querySelector('[aria-label="Run status"]');
      if (now?.textContent) words.add(now.textContent);
      requestAnimationFrame(look);
    };
    look();
  });
}
const statusWords = (page: Page) =>
  page.evaluate(() =>
    [
      ...(window as unknown as { __statusWords: Set<string> }).__statusWords,
    ].join("\n"),
  );

test("WEB-E2E-299 after five stops the environment stays away, and a message brings it back and the run goes on", async ({
  page,
  baseURL,
}) => {
  // Six starts and the four waits (65 s) of crates/tqa-gateway/src/manager/losses.rs.
  test.setTimeout(budget(6, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Five stops");
  await keep("stops", id);
  const [first, second] = ["Go on after five stops.", "Please try once more."];
  const answer = page.getByText("The run went on after five stops.");
  const news = page.locator(".environment-status");
  await say(page, first);
  await working(page);
  await keepStatusWords(page);
  for (const stop of [1, 2, 3, 4, 5]) {
    await stopEnvironment(id);
    if (stop === 5) break;
    // The header says it from the first on. Until it does, "Working…" is still the lost environment's, and the next stop
    // would find none running (seen on 27 Dec 2026). The first is replaced at once: its words stand for about 0.4 s.
    await expect
      .poll(() => statusWords(page), { timeout: scaled(30_000) })
      .toContain(
        stop === 1
          ? "Environment stopped once"
          : `Environment stopped ${String(stop)} times`,
      );
    // From the second on a sentence counts down too; then the run is at work again in the next environment.
    if (stop > 1)
      await expect(news).toHaveText(
        new RegExp(
          `^Environment stopped ${String(stop)} times; restarting (now|in \\d+ s)$`,
        ),
      );
    await expect(news).toHaveCount(0, { timeout: afterStart(60_000) });
    await expect(status(page)).not.toContainText("Environment stopped", {
      timeout: afterStart(60_000),
    });
    await working(page);
  }
  await expect(news).toHaveText(
    "Environment stopped 5 times. Send a message to try again.",
    { timeout: scaled(60_000) },
  );
  await expect(answer).toHaveCount(0);
  await expect(box(page)).toBeEnabled();
  // Nothing works any more, and nothing says so: here and on a page opened later (WEB-U-869).
  await expect(status(page)).toHaveText(/^Stopped/);
  await page.reload();
  await expect(mine(page)).toHaveCount(1);
  await expect(status(page)).toHaveText(/^Stopped/);
  await expect(page.getByText("Working…")).toHaveCount(0);

  await say(page, second);
  // The run that was broken off answers, once, and then the new message has its own answer.
  await expect(answer).toHaveCount(1, { timeout: afterStart(90_000) });
  await expect(
    page.getByText("Your message after the five stops arrived too."),
  ).toHaveCount(1, { timeout: afterStart(60_000) });
  await done(page);
  await expect(news).toHaveCount(0);
  await expect(mine(page)).toHaveCount(2);
  await page.reload();
  await expect(answer).toHaveCount(1);
  await expect(mine(page)).toHaveCount(2);
});

// Found by the story above on 28 Dec 2026: the second stop came as the replacement started, no other followed, and the
// page read "Working…" until its person did something.
test("WEB-E2E-376 an environment that stops again right after its start is replaced once more, and the run goes on", async ({
  page,
  baseURL,
}) => {
  // Three starts and the second loss's wait of 5 s.
  test.setTimeout(budget(3, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Two quick stops");
  await keep("quick", id);
  await say(page, "Go on after two quick stops.");
  await working(page);
  await keepStatusWords(page);
  await stopEnvironment(id, "replacement");
  // A microVM that ends before its runtime has registered is started once more at once, and not counted (SBX-F-038): the
  // second stop is no loss there. A container's is the next loss, with its count and its wait.
  await expect
    .poll(() => statusWords(page), { timeout: scaled(30_000) })
    .toContain(
      MICROVM ? "Environment stopped once" : "Environment stopped 2 times",
    );
  await expect(
    page.getByText("The run went on after two quick stops."),
  ).toHaveCount(1, { timeout: afterStart(90_000) });
  await done(page);
  await expect(page.locator(".environment-status")).toHaveCount(0);
  // It was never given up, so no failure was said.
  const said = await statusWords(page);
  expect(said).not.toContain("Stopped");
  if (MICROVM) expect(said).not.toContain("Environment stopped 2 times");
  await expect(
    page.getByText(/ended by the system|The agent stopped while starting/),
  ).toHaveCount(0);
});

test("WEB-E2E-300 a full workspace says so, and the person's next message makes room and goes on", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "A full workspace");
  if (MICROVM) {
    // The microVM's disk is the bound: the command fails, the page says why, and the agent asks.
    await say(page, "Fill the microVM's disk.");
    await expect(
      page.getByText("The disk is full. May I delete big.bin?"),
    ).toBeVisible({ timeout: afterStart(90_000) });
    await done(page);
    await expect(
      page.getByText(
        "The workspace is full. Ask the agent to delete what you don't need.",
      ),
    ).toBeVisible();
  } else {
    // In Docker the gateway measures the files and stops the run past the quota and its margin.
    await say(page, "Fill the workspace past its quota.");
    await expect(
      page
        .getByText(
          /^The run stopped: this workspace went too far over its storage quota\. Ask the agent to delete/,
        )
        .first(),
    ).toBeVisible({ timeout: afterStart(90_000) });
    await expect(status(page)).not.toHaveText(/^Working/);
  }

  await say(page, "Yes, delete big.bin.");
  await expect(
    page.getByText("I deleted big.bin. There is room again."),
  ).toBeVisible({ timeout: afterStart(90_000) });
  await done(page);
  await say(page, "Thank you. Go on.");
  await expect(page.getByText("We went on after making room.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await expect(mine(page)).toHaveCount(3);
});

test("WEB-E2E-301 a model that is down: the second one answers, and the page says so with the names the person knows", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "A model is down", "first");
  await say(page, "Answer though a model is down.");
  await expect(page.getByText("The second model answered.")).toBeVisible({
    timeout: afterStart(180_000),
  });
  await done(page);
  // The model picker calls them "First model" and "Fixture"; an administrator's route names are nothing a person sees.
  const notice = page.getByText(/^Switched to .+ \(.+ unavailable\)$/);
  await expect(notice).toHaveCount(1);
  await expect(notice).toHaveText(
    /^Switched to Fixture \(First model unavailable\)$/i,
  );
  await page.reload();
  await expect(notice).toHaveCount(1);
});
