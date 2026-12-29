import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { pick } from "./choices";
import { box, done, say, status, working } from "./everyday";
import { rowMenu } from "./settings-page";
import { budget, scaled } from "./stack-start";
import { reviewOutput } from "./ux-capture";

// A connector while tasks use it, on the real stack: before, calls ended within seconds, and nobody changed a connector
// under a task that was at work (the function lists of 27 Dec 2026). The driver (web_connector_life.py) runs the desk, whose
// files stay filed whether or not anybody waits for the answer, and reads at the end that it holds each thing once.
test.skip(
  process.env.TQA_STACK_SUITE !== "connector-life",
  "Requires the connector life stack",
);
// One worker plays them in this order: the last three change the connector itself.
test.describe.configure({ retries: 0 });
test.use({ trace: "retain-on-failure", screenshot: "only-on-failure" });

const DESK = "desk";
const env = (name: string) => {
  const value = process.env[name];
  if (!value) throw new Error(`The driver must supply ${name}`);
  return value;
};
const review = reviewOutput(
  process.env.TQA_LIFE_DIR ?? "",
  "connector-life-stack.spec.ts",
);
const marker = (name: string) => join(env("TQA_LIFE_MARKERS"), name);

test.beforeAll(async () => {
  await mkdir(env("TQA_LIFE_DIR"), { recursive: true });
});

async function signedIn(page: Page) {
  await page.goto("/login");
  await page
    .getByLabel("Email", { exact: true })
    .fill("connector@example.invalid");
  await page
    .getByLabel("Password", { exact: true })
    .fill(env("TQA_STACK_PASSWORD"));
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(box(page)).toBeVisible();
}
async function open(page: Page, task: string) {
  const tasks = JSON.parse(env("TQA_LIFE_TASKS")) as Record<string, string>;
  await page.goto(`/c/${tasks[task] ?? ""}`);
  await expect(box(page)).toBeEnabled();
}
/** Waits until the desk has `title`: the call arrived, whatever becomes of its answer. */
async function filed(title: string) {
  await expect
    .poll(
      async () =>
        (
          JSON.parse(
            await readFile(marker("filed"), "utf8").catch(() => "[]"),
          ) as { title: string }[]
        ).filter((item) => item.title === title).length,
      { message: `the desk has ${title}`, timeout: budget(1, 60_000) },
    )
    .toBe(1);
}
const answer = (page: Page, text: string) =>
  page.locator(".markdown-answer").filter({ hasText: text });
/** The turn's activity, opened: it folds when the run ends. */
async function activity(page: Page) {
  const heading = page.locator(".activity-heading").last();
  await expect(heading).toBeVisible();
  if ((await heading.getAttribute("aria-expanded")) === "false")
    await heading.click();
}
/** The administrator's page beside the task's. */
async function settings(page: Page) {
  const beside = await page.context().newPage();
  await beside.goto("/settings/connectors");
  await expect(
    beside.getByRole("row", { name: new RegExp(`\\b${DESK}\\b`) }),
  ).toBeVisible();
  return beside;
}
async function edit(
  beside: Page,
  change: (dialog: ReturnType<Page["getByRole"]>) => Promise<void>,
) {
  await beside.getByRole("button", { name: `Edit connector ${DESK}` }).click();
  const dialog = beside.getByRole("dialog", { name: `Edit connector ${DESK}` });
  await change(dialog);
  await dialog.getByRole("button", { name: "Save connector" }).click();
  await expect(beside.getByText(`Saved connector ${DESK}.`)).toBeVisible();
}

test("WEB-E2E-330 a call longer than a minute goes to its end, and the page says what it waits for", async ({
  page,
}) => {
  test.setTimeout(budget(1, 240_000));
  await signedIn(page);
  await open(page, "long");
  await say(page, "When the desk takes long, wait for it.");
  await filed("Long");
  await expect(
    page.getByRole("button", { name: `Using file_slowly on ${DESK}…` }),
  ).toBeVisible();
  await review.capture(page, "long-call-running");
  await done(page, 150_000);
  await expect(answer(page, "It is filed.")).toBeVisible();
});

test("WEB-E2E-331 Stop during a call: the agent is told that it may have been done, and nothing asks again", async ({
  page,
}) => {
  test.setTimeout(budget(1, 180_000));
  await signedIn(page);
  await open(page, "stopped");
  await say(page, "File it and I will stop you.");
  await filed("Stopped");
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await expect(status(page)).toHaveText(/^Stopped/, {
    timeout: scaled(15_000),
  });
  await activity(page);
  await review.capture(page, "stopped-call");
  await say(page, "What became of it?");
  await done(page);
  await expect(answer(page, "I look at the desk first.")).toBeVisible();
});

test("WEB-E2E-332 the server restarts during a call: the run goes on, and the page says that it may have been done", async ({
  page,
}) => {
  test.setTimeout(budget(2, 240_000));
  await signedIn(page);
  await open(page, "restarted");
  await say(page, "File it over a restart.");
  await filed("Restarted");
  await writeFile(marker("restart-wanted"), "while the desk files");
  await expect
    .poll(() => readFile(marker("restarted"), "utf8").catch(() => ""), {
      timeout: scaled(180_000),
    })
    .toBe("ok");
  // Nobody writes again: the same run reads what became of its call.
  await done(page, 120_000);
  await expect(answer(page, "It may be filed")).toBeVisible();
  await activity(page);
  await expect(
    page.getByText(
      `${DESK} was reached, but its answer was lost; it may have done what was asked`,
    ),
  ).toBeVisible();
  await review.capture(page, "restarted-call");
});

test("WEB-E2E-333 only one of its tools is allowed: the agent's next task has that one alone", async ({
  page,
}) => {
  test.setTimeout(budget(1, 180_000));
  await signedIn(page);
  const beside = await settings(page);
  await edit(beside, async (dialog) => {
    await pick(beside, "Tools the agent may use", "Only these", dialog);
    await dialog.getByLabel("Tool names, one per line").fill("file");
  });
  await expect(
    beside.getByRole("row", { name: new RegExp(`\\b${DESK}\\b`) }),
  ).toContainText("1 tool allowed");
  await beside.close();
  await open(page, "fewer");
  await say(page, "File it with the slow tool.");
  await done(page);
  await expect(answer(page, "Filed with the tool I have.")).toBeVisible();
  await filed("Fewer, at once");
  await activity(page);
  await review.capture(page, "fewer-tools");
});

test("WEB-E2E-334 turned off under a task at work: its next call is refused in words; on again, it works again", async ({
  page,
}) => {
  test.setTimeout(budget(2, 240_000));
  await signedIn(page);
  const beside = await settings(page);
  await open(page, "off");
  await say(page, "File two things.");
  await filed("Before");
  await working(page);
  await edit(beside, (dialog) =>
    dialog.getByLabel("Enabled", { exact: true }).click(),
  );
  await expect(
    beside.getByRole("row", { name: new RegExp(`\\b${DESK}\\b`) }),
  ).toContainText("Off");
  await done(page, 120_000);
  await expect(answer(page, "The second one was refused.")).toBeVisible();
  await activity(page);
  await expect(
    page.getByText(`${DESK} is not available in this task`),
  ).toBeVisible();
  await review.capture(page, "turned-off");
  await edit(beside, (dialog) =>
    dialog.getByLabel("Enabled", { exact: true }).click(),
  );
  await say(page, "File the second one now.");
  await done(page, 120_000);
  await expect(answer(page, "Now both are filed.")).toBeVisible();
  await filed("On again");
});

test("WEB-E2E-335 deleted under a task at work: its next call is refused in words, and the list is without it", async ({
  page,
}) => {
  test.setTimeout(budget(1, 240_000));
  await signedIn(page);
  const beside = await settings(page);
  await open(page, "deleted");
  await say(page, "File two more.");
  await filed("Before the end");
  await working(page);
  await rowMenu(
    beside,
    `More actions for connector ${DESK}`,
    `Delete connector ${DESK}`,
  );
  await beside
    .getByRole("dialog", { name: `Delete connector ${DESK}?` })
    .getByRole("button", { name: "Delete connector" })
    .click();
  await expect(beside.getByText(`Deleted connector ${DESK}.`)).toBeVisible();
  await expect(
    beside.getByRole("row", { name: new RegExp(`\\b${DESK}\\b`) }),
  ).toHaveCount(0);
  await done(page, 120_000);
  await expect(answer(page, "The desk is gone.")).toBeVisible();
  await activity(page);
  await expect(
    page.getByText(`${DESK} is not available in this task`),
  ).toBeVisible();
  await review.capture(page, "deleted");
});
