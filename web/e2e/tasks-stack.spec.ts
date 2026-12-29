import { randomUUID } from "node:crypto";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { openCard } from "./cards";
import { chooseEnvironment, confirmEnvironment } from "./environment";
import {
  box,
  done,
  limit,
  mine,
  MICROVM,
  say,
  status,
  task,
  working,
  writing,
} from "./everyday";
import { chooseModel } from "./model";
import { account } from "./people";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// A task from the person's side on the real stack: stopped, moved, restarted, deleted and waiting. The scripted model
// answers by the phrase in a task's first message (deploy/tests/fixtures/tasks.json).
test.skip(
  process.env.TQA_STACK_SUITE !== "tasks",
  "Requires the tasks stack suite",
);

async function picture(page: Page, name: string) {
  const folder = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!folder) return;
  await mkdir(folder, { recursive: true });
  await page.screenshot({ path: join(folder, `tasks-${name}.png`) });
}

/** Asks the driver (demo_tasks.Hands) for what the browser can't do, and gives its answer. */
async function ask<Answer>(request: { do: "restart" | "look"; id?: string }) {
  const folder = process.env.TQA_TASKS_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_TASKS_MARKERS");
  await rm(join(folder, "answer"), { force: true });
  // Whole or not at all: the driver reads the request once it exists.
  await writeFile(join(folder, "ask.partial"), JSON.stringify(request));
  await rename(join(folder, "ask.partial"), join(folder, "ask"));
  const read = () => readFile(join(folder, "answer"), "utf8").catch(() => null);
  await expect.poll(read, { timeout: scaled(300_000) }).not.toBeNull();
  const answer = JSON.parse((await read()) ?? "{}") as {
    ok?: Answer;
    failed?: string;
  };
  if (answer.ok === undefined)
    throw new Error(`The driver failed: ${answer.failed ?? "no answer"}`);
  return answer.ok;
}
/** What still bears a task's or a workspace's id: entries under the storage root, and containers. */
const look = (id: string) =>
  ask<{ paths: string[]; containers: number }>({ do: "look", id });

/** The output of the newest command whose line matches. Its group is opened first if the run's end folded it. */
async function output(page: Page, command: RegExp) {
  const line = page.getByRole("button", { name: command }).last();
  if (!(await line.isVisible()))
    await page.locator(".activity-heading").last().click();
  await openCard(line);
  return page
    .getByRole("listitem")
    .filter({ has: line })
    .getByRole("article", { name: "shell tool call" })
    .getByLabel("Result");
}
/** A file of the task's workspace as the page would download it, or null while it isn't there. */
async function file(page: Page, id: string, path: string) {
  const got = await page.request.get(
    `/api/v1/conversations/${id}/files/download?path=${path}`,
  );
  return got.ok() ? await got.text() : null;
}

test("WEB-E2E-316 Stop ends a loud command and every child it started, and the next message goes", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "A loud build");
  await say(page, "Build loudly until I stop you.");
  await working(page);
  // Three children write a mark five times a second and don't listen to a polite end; the third has lost its parent.
  for (const child of ["one", "two", "three"])
    await expect
      .poll(async () => (await file(page, id, `beat-${child}`)) ?? "", {
        timeout: afterStart(60_000),
      })
      .toContain("x\nx");
  // Long enough for more than the megabyte of output the server keeps.
  await page.waitForTimeout(15_000);
  await picture(page, "316-running");
  await expect(status(page)).toHaveText(/^Working…/);

  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await expect(status(page)).toHaveText(/^Stopped/, {
    timeout: scaled(30_000),
  });
  await say(page, "Is anything left of it?");
  await expect(page.getByText("I looked for what was left.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await expect(await output(page, /^Ran a command: a=\$/)).toContainText(
    "all three children are dead",
  );
  await expect(mine(page)).toHaveCount(2);
  await picture(page, "316-after");
});

test("WEB-E2E-317 the model and the environment are changed in a running conversation; files and history stay, and a program of the old environment is over", async ({
  page,
  baseURL,
}) => {
  test.skip(MICROVM, "The microVM installation offers one environment");
  test.setTimeout(budget(4, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Moves to a desktop");
  const template = async () =>
    (
      (await (
        await page.request.get(`/api/v1/conversations/${id}`)
      ).json()) as { template: string }
    ).template;
  await say(page, "Start a program and write a note.");
  await expect(
    page.getByText("The note is written and the program runs."),
  ).toBeVisible({ timeout: afterStart(60_000) });
  await done(page);
  // A watcher is the program that outlives the run that started it.
  await expect(page.getByText("Watching: 1")).toBeVisible();
  const beats = async () => (await file(page, id, "beat"))?.length ?? 0;
  const before = await beats();
  await expect.poll(beats, { timeout: scaled(30_000) }).toBeGreaterThan(before);

  // Another model, for the next message and at once.
  await chooseModel(page, "second");
  await say(page, "Who answers now?");
  await expect(page.getByText("The second model answered.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await chooseModel(page, "local");

  // To Desktop, with the program still running in the old environment.
  await chooseEnvironment(page, "Desktop");
  await confirmEnvironment(page, "Desktop");
  await say(page, "Is my note still there?");
  await expect(
    page.getByText("The note came along to the desktop."),
  ).toBeVisible({ timeout: afterStart(120_000) });
  await done(page);
  await expect(
    page.getByText("Switched to Desktop", { exact: true }),
  ).toHaveCount(1);
  expect(await template()).toBe("desktop");
  await expect(page.getByText("Watching: 1")).toHaveCount(0);
  const moved = await output(page, /^Ran a command: cat note\.txt; a=/);
  await expect(moved).toContainText("Sofa 900");
  await expect(moved).toContainText("the program is over");
  await picture(page, "317-desktop");

  // And back to a smaller one.
  await chooseEnvironment(page, "Minimal");
  await confirmEnvironment(page, "Minimal");
  await say(page, "Add the lamp.");
  await expect(page.getByText("The note came back as well.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  expect(await template()).toBe("minimal");
  expect(await file(page, id, "note.txt")).toBe("Sofa 900\nLamp 40\n");

  // The whole conversation is there after a reload, each answer once.
  await page.reload();
  await expect(mine(page)).toHaveCount(4);
  for (const answer of [
    "The note is written and the program runs.",
    "The second model answered.",
    "The note came along to the desktop.",
    "The note came back as well.",
  ])
    await expect(page.getByText(answer)).toHaveCount(1);
  await expect(
    page.getByText("The first model answered, not the second."),
  ).toHaveCount(0);
});

test("WEB-E2E-318 web, database and gateway go down together: the half-written text stays, and the run answers once", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(3, 420_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "Everything restarts");
  await say(page, "Answer after everything restarted.");
  await working(page);
  const [half, rest] = ["Order 12 oak chairs", " and deliver before Friday."];
  await box(page).pressSequentially(half);
  // The driver's stop and start take a while: the page is watched meanwhile, as a person would see it.
  const restarted = ask<number>({ do: "restart" });
  const away = page.getByText("Reconnecting to the task…", { exact: true });
  await expect(away).toBeVisible({ timeout: scaled(120_000) });
  await picture(page, "318-down");
  await expect(box(page)).toHaveValue(half);
  expect(await restarted).toBe(1);
  await expect(away).toHaveCount(0, { timeout: afterStart(120_000) });

  const answer = page.getByText("The answer came after the restart.");
  await expect(answer).toHaveCount(1, { timeout: afterStart(180_000) });
  await done(page);
  await expect(box(page)).toHaveValue(half);
  await picture(page, "318-back");

  // The person writes on where they were, still signed in.
  await box(page).press("End");
  await box(page).pressSequentially(rest);
  await box(page).press("Enter");
  await expect(
    page.getByText("The text you were writing arrived whole."),
  ).toHaveCount(1, { timeout: afterStart(60_000) });
  await done(page);
  await expect(mine(page).last()).toContainText(half + rest);
  await page.reload();
  await expect(answer).toHaveCount(1);
  await expect(mine(page)).toHaveCount(2);
});

/** Deletes the open task from its header's menu, after confirming. */
async function deleteOpenTask(page: Page, title: string) {
  await page
    .getByRole("region", { name: "Task header" })
    .getByRole("button", { name: `More actions for ${title}` })
    .click();
  await page.getByRole("menuitem", { name: "Delete task" }).click();
  await page
    .getByRole("dialog", { name: "Delete task" })
    .getByRole("button", { name: "Delete task" })
    .click();
  await expect(page.getByRole("dialog")).toHaveCount(0, {
    timeout: scaled(60_000),
  });
}

test("WEB-E2E-319 a deleted task and a deleted workspace leave nothing on the disk, and the copy still works", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(4, 480_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const name = `Shop plan ${randomUUID().slice(0, 8)}`;
  const inWorkspace = async (title: string, workspace: string) => {
    const made = await page.request.post("/api/v1/conversations", {
      headers: writing(baseURL),
      data: { title, model_route: "local", workspace_id: workspace },
    });
    expect(made.status()).toBe(201);
    const { id } = (await made.json()) as { id: string };
    await page.goto(`/c/${id}`);
    await expect(box(page)).toBeEnabled();
    return id;
  };
  const made = await page.request.post("/api/v1/workspaces", {
    headers: writing(baseURL),
    data: { name },
  });
  expect(made.status()).toBe(201);
  const { id: plan } = (await made.json()) as { id: string };
  const writer = await inWorkspace("Writes the plan", plan);
  await say(page, "Write the plan for the shop.");
  await expect(page.getByText("The plan is written.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);

  // A copy, made on the page, with a task of its own that has read the plan.
  const actions = async (of: string, action: string) => {
    await page.goto("/workspaces");
    await page
      .getByRole("main")
      .getByRole("button", { name: `More actions for ${of}`, exact: true })
      .click();
    await page.getByRole("menuitem", { name: action, exact: true }).click();
  };
  await actions(name, "Make a copy");
  await page
    .getByRole("dialog", { name: `Copy “${name}”` })
    .getByRole("button", { name: "Make a copy", exact: true })
    .click();
  const copied = async () => {
    const { items } = (await (
      await page.request.get("/api/v1/workspaces")
    ).json()) as { items: { id: string; name?: string; state?: string }[] };
    const found = items.find((item) => item.name === `${name} (copy)`);
    return found && (found.state ?? "ready") === "ready" ? found.id : "";
  };
  await expect.poll(copied, { timeout: scaled(120_000) }).not.toBe("");
  const reader = await inWorkspace("Reads the copy", await copied());
  await say(page, "Read the plan in the copy.");
  await expect(page.getByText("The copy has the plan.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);

  // A task deleted from its own header while its run goes on.
  const busy = await task(page, baseURL, "Works until deleted");
  await say(page, "Work until I delete you.");
  await working(page);
  await expect
    .poll(() => file(page, busy, "busy.txt"), { timeout: afterStart(60_000) })
    .toBe("busy\n");
  const alive = await look(busy);
  expect(alive.containers, "the environment is there").toBe(1);
  expect(
    alive.paths.some((path) => path.startsWith("runtime-state/")),
    `its state is there: ${alive.paths.join(", ")}`,
  ).toBe(true);
  await deleteOpenTask(page, "Works until deleted");
  await expect(
    page.getByRole("link", { name: "Works until deleted" }),
  ).toHaveCount(0);
  expect(
    (await page.request.get(`/api/v1/conversations/${busy}`)).status(),
  ).toBe(404);
  // Within minutes (docs/user-guide/tasks.md): the server clears up once a minute. The files in its workspace stay, as
  // the dialog said, and with them what is recorded of their changes.
  const traces = async (id: string) => {
    const { paths, containers } = await look(id);
    return [
      ...paths.filter((path) => !/^(workspaces|changes)\//.test(path)),
      ...Array.from({ length: containers }, () => "a container"),
    ];
  };
  await expect
    .poll(() => traces(busy), {
      timeout: scaled(240_000),
      intervals: [5_000],
    })
    .toEqual([]);

  // The workspace with its finished task: the page says what goes, and it goes.
  const { paths: kept } = await look(plan);
  for (const place of ["workspaces/", "changes/"])
    expect(
      kept.some((path) => path.startsWith(place)),
      `${place} is there: ${kept.join(", ")}`,
    ).toBe(true);
  await actions(name, "Delete");
  const dialog = page.getByRole("dialog", { name: "Delete workspace" });
  await expect(dialog).toContainText(`Delete “${name}” and its 1 task?`);
  await picture(page, "319-workspace");
  await dialog.getByRole("button", { name: "Delete", exact: true }).click();
  await expect(page.getByText(name, { exact: true })).toHaveCount(0);
  await expect
    .poll(async () => (await look(plan)).paths, {
      timeout: scaled(240_000),
      intervals: [5_000],
    })
    .toEqual([]);
  await expect
    .poll(() => traces(writer), {
      timeout: scaled(240_000),
      intervals: [5_000],
    })
    .toEqual([]);
  expect(
    (await page.request.get(`/api/v1/conversations/${writer}`)).status(),
  ).toBe(404);

  // The copy never depended on it.
  await page.goto(`/c/${reader}`);
  await say(page, "Is it still there?");
  await expect(page.getByText("The copy still has the plan.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  expect(await file(page, reader, "plan.txt")).toBe(
    "Order 12 oak chairs\nand 2 lamps\n",
  );
});

test("WEB-E2E-320 three people wait for one place, and each one's number counts down", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(4, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  // Neither a person's own limit nor the desktops' may pass the places there are: they go first and come back last.
  const resetDesktops = await limit(page, baseURL, "desktop.max_sessions", 1);
  const resetOwn = await limit(page, baseURL, "admission.per_user", 1);
  const resetAll = await limit(page, baseURL, "admission.slots", 1);
  const people: Awaited<ReturnType<typeof account>>[] = [];
  const free = (words: string) => `Waiting for a free slot · ${words}`;
  const stop = async (of: Page) => {
    await of.getByRole("button", { name: "Stop", exact: true }).click();
    await expect(status(of)).toHaveText(/^Stopped/);
  };
  try {
    const PHRASE = "Hold the place until I stop you.";
    await task(page, baseURL, "Has the place");
    await say(page, PHRASE);
    await working(page);
    for (const [n, name] of ["first", "second", "third"].entries()) {
      const person = await account(page, browser, baseURL, `line-${name}`);
      people.push(person);
      await person.page.goto("/");
      await say(person.page, PHRASE);
      await expect(status(person.page)).toHaveText(
        free(n === 0 ? "next" : `${String(n)} ahead`),
      );
    }
    const [first, second, third] = people.map((person) => person.page) as [
      Page,
      Page,
      Page,
    ];
    await picture(third, "320-third");
    // The number survives a reload.
    await third.reload();
    await expect(status(third)).toHaveText(free("2 ahead"));

    await stop(page);
    await working(first);
    await expect(status(second)).toHaveText(free("next"));
    await expect(status(third)).toHaveText(free("1 ahead"));

    // Somebody gives up: the one behind moves up without anybody's run ending.
    await second.getByRole("button", { name: "Cancel this message" }).click();
    await expect(status(third)).toHaveText(free("next"));
    await stop(first);
    await working(third);
    await stop(third);
  } finally {
    // A holder left running would keep the place for ten minutes.
    for (const each of [page, ...people.map((person) => person.page)]) {
      const button = each.getByRole("button", { name: "Stop", exact: true });
      if (await button.isVisible()) await button.click();
    }
    for (const person of people) await person.context.close();
    await resetAll();
    await resetOwn();
    await resetDesktops();
  }
});
