import { randomUUID } from "node:crypto";

import { expect, test, type Page } from "@playwright/test";

import { addFromPlus } from "./choices";
import {
  box,
  done,
  say,
  status,
  task,
  taskOf,
  working,
  writing,
} from "./everyday";
import { openFilesPanel } from "./files-panel";
import {
  account,
  channel,
  leave,
  members,
  sandboxes,
  scripted,
} from "./people";
import { allowKey } from "./route-keys";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Two people on one installation, on the real stack. Each story had only the fake front's or the server's own test (the
// function lists of 27 Dec 2026). The administrator is the person who is there first; the other one is invited.
test.skip(
  process.env.TQA_STACK_SUITE !== "people",
  "Requires the people stack suite",
);

const composer = (page: Page) =>
  page.getByRole("form", { name: "Post to the channel" });
async function post(page: Page, text: string) {
  await composer(page).getByLabel("Your message").fill(text);
  await composer(page).getByRole("button", { name: "Send" }).click();
}
const saidBy = (page: Page, name: string, text: string) =>
  page
    .getByRole("article", { name: new RegExp(`^#\\d+ ${name}`) })
    .filter({ hasText: text });

test("WEB-E2E-303 a colleague's post wakes an idle agent, which reads it and answers for both to see", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const colleague = await account(page, browser, baseURL, "reader");
  try {
    const AGENT = "Opening hours";
    const id = await task(page, baseURL, AGENT);
    await say(page, "Answer in the channel for me.");
    await done(page);

    const place = await channel(page, `hours-${randomUUID().slice(0, 8)}`);
    await scripted("answers", place);
    await members(page, colleague.email, AGENT);

    // The colleague finds the channel on their own page and asks everybody in it. Nobody is named and nobody writes in
    // the agent's task: the post alone wakes it.
    await colleague.page.goto(`/channels/${place}`);
    const question = "When do we open on Monday?";
    await post(colleague.page, question);
    for (const each of [colleague.page, page]) {
      await expect(each.getByText(question, { exact: true })).toBeVisible();
      await expect(
        saidBy(each, AGENT, "We open at nine on Monday."),
      ).toBeVisible({ timeout: afterStart(60_000) });
    }

    // Its owner finds the woken run in the agent's own task, ended; no second answer comes.
    await page.goto(`/c/${id}`);
    await expect(page.getByText("I answered in the channel.")).toBeVisible();
    await expect(status(page)).toHaveText(/^Done/);
    await expect(
      saidBy(colleague.page, AGENT, "We open at nine on Monday."),
    ).toHaveCount(1);
  } finally {
    await colleague.context.close();
  }
});

test("WEB-E2E-304 a file on a post reaches the other person and the agent it wakes", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const colleague = await account(page, browser, baseURL, "seller");
  try {
    const AGENT = "Price lists";
    const id = await task(page, baseURL, AGENT);
    await say(page, "Read the lists people post.");
    await done(page);
    const place = await channel(page, `prices-${randomUUID().slice(0, 8)}`);
    await scripted("files", place);
    await members(page, colleague.email, AGENT);

    // A line that is nowhere but in the file: the driver looks for it in what the agent's command gave.
    const line = `An oak chair costs ${randomUUID()}.`;
    await leave("file", { task: id, line });
    await colleague.page.goto(`/channels/${place}`);
    await composer(colleague.page)
      .getByLabel("Choose files to attach")
      .setInputFiles({
        name: "prices.txt",
        mimeType: "text/plain",
        buffer: Buffer.from(`${line}\n`),
      });
    await expect(
      composer(colleague.page).getByRole("list", { name: "Files to send" }),
    ).toContainText("prices.txt");
    await post(colleague.page, "Here is the new price list.");

    await expect(
      saidBy(page, AGENT, "I have read the price list."),
    ).toBeVisible({ timeout: afterStart(60_000) });
    const files = page.getByRole("list", { name: /^Files of #\d+$/ });
    const coming = page.waitForEvent("download");
    await files.getByRole("link", { name: /^prices\.txt/ }).click();
    const download = await coming;
    expect(download.suggestedFilename()).toBe("prices.txt");
    const parts: Buffer[] = [];
    for await (const part of await download.createReadStream())
      parts.push(part as Buffer);
    expect(Buffer.concat(parts).toString()).toBe(`${line}\n`);
  } finally {
    await colleague.context.close();
  }
});

/** Shares the signed-in person's workspace `name` with `email`, who may edit, from the Workspaces page. */
async function share(page: Page, name: string, email: string) {
  await page.goto("/workspaces");
  await page
    .getByRole("main")
    .getByRole("button", { name: `More actions for ${name}`, exact: true })
    .click();
  await page.getByRole("menuitem", { name: "Share", exact: true }).click();
  const dialog = page.getByRole("dialog", { name: `Share “${name}”` });
  await dialog.getByRole("textbox", { name: "Email" }).fill(email);
  await dialog.getByRole("button", { name: "Access: Can view" }).click();
  await page.getByRole("menuitemradio", { name: /Can edit/ }).click();
  await dialog.getByRole("button", { name: "Share", exact: true }).click();
  await expect(dialog.getByText(email)).toBeVisible();
  return dialog;
}
/** A new workspace of the signed-in person, made on the page; its id. */
async function workspace(page: Page, name: string) {
  await page.goto("/workspaces");
  await page.getByRole("button", { name: "New workspace" }).first().click();
  const naming = page.getByRole("dialog", { name: "New workspace" });
  await naming.getByRole("textbox", { name: "Name" }).fill(name);
  await naming.getByRole("button", { name: "Create" }).click();
  await expect(naming).toHaveCount(0);
  const listed = await page.request.get("/api/v1/workspaces");
  const { items } = (await listed.json()) as {
    items: { id: string; name?: string }[];
  };
  const found = items.find((item) => item.name === name);
  if (!found) throw new Error(`No workspace named ${name}`);
  return found.id;
}
/** Starts a task on the workspace `name` from its row's menu; the task's id. */
async function startIn(page: Page, name: string, text: string) {
  await page.goto("/workspaces");
  await page
    .getByRole("main")
    .getByRole("button", { name: `More actions for ${name}`, exact: true })
    .click();
  await page
    .getByRole("menuitem", { name: "New task here", exact: true })
    .click();
  await expect(
    page
      .getByRole("form", { name: "Message composer" })
      .getByRole("button", { name: `Workspace: ${name}`, exact: true }),
  ).toBeVisible();
  await box(page).fill(text);
  await expect(page.getByRole("button", { name: "Send" })).toBeEnabled({
    timeout: scaled(30_000),
  });
  await box(page).press("Enter");
  await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
  return taskOf(page);
}

test("WEB-E2E-305 a colleague works on a shared workspace from their own page", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(3, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const colleague = await account(page, browser, baseURL, "editor");
  try {
    const NAME = "Shop handbook";
    await workspace(page, NAME);
    await share(page, NAME, colleague.email);
    const first = await startIn(page, NAME, "Write the shop's handbook.");
    await working(page);
    await expect
      .poll(
        async () =>
          (
            await page.request.get(`/api/v1/conversations/${first}/files`)
          ).ok() &&
          (
            await (
              await page.request.get(`/api/v1/conversations/${first}/files`)
            ).text()
          ).includes("handbook.txt"),
        { timeout: afterStart(30_000) },
      )
      .toBe(true);

    // The colleague finds it in their list, chooses it, and is told that the task waits for it.
    const theirs = await startIn(
      colleague.page,
      NAME,
      "Read what my colleague wrote.",
    );
    await leave("handbook", { task: theirs });
    await expect(status(colleague.page)).toHaveText(
      "Waiting for the workspace",
      { timeout: scaled(60_000) },
    );
    await page.getByRole("button", { name: "Stop", exact: true }).click();
    await expect(status(page)).toHaveText("Stopped");

    await done(colleague.page);
    await expect(
      colleague.page.getByText("I read my colleague's handbook."),
    ).toBeVisible();
    const panel = await openFilesPanel(colleague.page);
    await expect(panel.getByText("handbook.txt")).toBeVisible();
    // The files are shared, the tasks aren't.
    const asked = await colleague.page.request.get(
      `/api/v1/conversations/${first}/events`,
    );
    expect(asked.status()).toBe(403);
  } finally {
    await colleague.context.close();
  }
});

/**
 * Both writers of a task at work, by their files: its watcher, and the command of its run. The header says "Watching"
 * only once that run has ended, as the runtime journals a watcher's start between runs (ADR-0042).
 */
async function bothAtWork(page: Page, id: string) {
  await working(page);
  const files = async () =>
    (await page.request.get(`/api/v1/conversations/${id}/files`)).text();
  for (const beats of ["watcher-beats.txt", "run-beats.txt"])
    await expect.poll(files, { timeout: afterStart(30_000) }).toContain(beats);
  // Some beats of each before the cut; the driver reads them from the workspace.
  await page.waitForTimeout(6000);
}
/** The person's sandbox is gone within seconds; then longer than the driver allows a late beat, with nothing back. */
async function goneForGood(admin: Page, id: string) {
  await expect
    .poll(() => sandboxes(admin, id), { timeout: scaled(20_000) })
    .toBe(0);
  await admin.waitForTimeout(20_000);
  expect(await sandboxes(admin, id)).toBe(0);
}
const now = () => Date.now() / 1000;

test("WEB-E2E-306 a share taken back stops the colleague's run and watcher, and given again lets them go on", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(3, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const colleague = await account(page, browser, baseURL, "guest");
  try {
    const NAME = "Shared files";
    const id = await workspace(page, NAME);
    const dialog = await share(page, NAME, colleague.email);
    const theirs = await startIn(
      colleague.page,
      NAME,
      "Keep the shared files going.",
    );
    await bothAtWork(colleague.page, theirs);
    expect(await sandboxes(page, theirs)).toBe(1);

    await dialog
      .getByRole("button", { name: `Remove ${colleague.email}` })
      .click();
    const cut = now();
    await expect(dialog.getByText(colleague.email)).toHaveCount(0);
    await goneForGood(page, theirs);
    await leave("share", { workspace: id, cut, left: now() });

    // The colleague's page, which nobody touched: the run and the watcher have ended, the task can still be read.
    await expect(status(colleague.page)).toHaveText("Stopped");
    await expect(colleague.page.getByText(/^Watching: /)).toHaveCount(0);
    const again = "Go on, please.";
    await say(colleague.page, again);
    const refused = colleague.page
      .getByRole("region", { name: "Transcript" })
      .getByText(/^Not sent\. You can no longer edit this workspace/);
    await expect(refused).toBeVisible();
    await expect(refused).toContainText(
      "Ask the workspace's owner for Can edit.",
    );
    // The words aren't lost, and with the share back the same message goes.
    await expect(box(colleague.page)).toHaveValue(again);
    await share(page, NAME, colleague.email);
    await box(colleague.page).press("Enter");
    await expect(colleague.page.getByText("I am back at work.")).toBeVisible({
      timeout: afterStart(30_000),
    });
    await expect(colleague.page.getByText(/^Watching: /)).toHaveCount(0);
  } finally {
    await colleague.context.close();
  }
});

test("WEB-E2E-307 a person disabled while their agent works: signed out, and nothing of theirs runs on", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(3, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const person = await account(page, browser, baseURL, "leaver");
  try {
    const NAME = "Own files";
    const id = await workspace(person.page, NAME);
    const theirs = await startIn(person.page, NAME, "Keep my own files going.");
    await bothAtWork(person.page, theirs);
    expect(await sandboxes(page, theirs)).toBe(1);

    await page.goto("/settings/people");
    const menu = page.getByRole("button", {
      name: `More actions for ${person.email}`,
    });
    await menu.click();
    await page
      .getByRole("menuitem", { name: `Disable ${person.email}` })
      .click();
    await page
      .getByRole("dialog", { name: `Disable ${person.email}?` })
      .getByRole("button", { name: "Disable account" })
      .click();
    const cut = now();
    // Their open page goes to sign-in by itself.
    await expect(person.page).toHaveURL(/\/login/, {
      timeout: scaled(60_000),
    });
    await goneForGood(page, theirs);
    await leave("disabled", { workspace: id, cut, left: now() });

    // Enabled again, nothing of before goes on by itself: the task answers when they write to it.
    await menu.click();
    await page
      .getByRole("menuitem", { name: `Enable ${person.email}` })
      .click();
    // Signing in before the server has them enabled is refused, so the page's own word comes first.
    await expect(
      page
        .getByRole("row")
        .filter({ has: menu })
        .getByRole("cell", { name: "Active", exact: true }),
    ).toBeVisible();
    await person.page.goto("/login");
    await person.page.getByLabel("Email", { exact: true }).fill(person.email);
    await person.page
      .getByLabel("Password", { exact: true })
      .fill(person.password);
    await person.page
      .getByRole("button", { name: "Sign in", exact: true })
      .click();
    await person.page.waitForURL((url) => !url.pathname.startsWith("/login"));
    await person.page.goto(`/c/${theirs}`);
    await expect(status(person.page)).toHaveText("Stopped");
    expect(await sandboxes(page, theirs)).toBe(0);
    await say(person.page, "I am here again.");
    await expect(person.page.getByText("I am back at work.")).toBeVisible({
      timeout: afterStart(30_000),
    });
  } finally {
    await person.context.close();
  }
});

test("WEB-E2E-308 my own password changed: this browser stays, the other one is signed out", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(scaled(180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const person = await account(page, browser, baseURL, "changer");
  const elsewhere = await browser.newContext({ baseURL });
  try {
    const login = (password: string) =>
      elsewhere.request.post("/api/v1/auth/login", {
        headers: { Origin: baseURL },
        data: { email: person.email, password },
      });
    expect((await login(person.password)).status()).toBe(200);
    const other = await elsewhere.newPage();
    await other.goto("/");
    await expect(box(other)).toBeVisible();

    const fresh = `synthetic-new-${randomUUID()}`;
    await person.page.goto("/settings/account");
    const section = person.page.getByRole("region", { name: "Password" });
    const field = (name: string) => section.getByLabel(name, { exact: true });
    await field("Current password").fill("not the password at all");
    await field("New password").fill(fresh);
    await field("Confirm new password").fill(fresh);
    const change = section.getByRole("button", { name: "Change password" });
    await change.click();
    await expect(field("Current password")).toHaveAccessibleDescription(
      /That isn’t your current password\./,
    );
    await field("Current password").fill(person.password);
    await change.click();
    await expect(
      section.getByText(
        "Your password was changed. You’re signed out everywhere else.",
      ),
    ).toBeVisible();
    await person.page.reload();
    await expect(section).toBeVisible();

    await other.goto("/settings/account");
    await expect(other).toHaveURL(/\/login/);
    expect((await login(person.password)).status()).toBe(401);
    expect((await login(fresh)).status()).toBe(200);
  } finally {
    await elsewhere.close();
    await person.context.close();
  }
});

test("WEB-E2E-309 Usage says the tokens that the model server reported for a person", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(1, 180_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const person = await account(page, browser, baseURL, "counted");
  try {
    await task(person.page, baseURL, "Two requests");
    await say(person.page, "Count what I use.");
    await done(person.page);
    // 4,321 + 123 and 5,000 + 77 (deploy/tests/fixtures/people.json).
    await page.goto("/settings/usage");
    await expect(
      page
        .getByRole("table", { name: "Usage by person" })
        .getByRole("row")
        .filter({ hasText: person.email }),
    ).toContainText("9\u202f521");
  } finally {
    await person.context.close();
  }
});

/** The administrator's requests, each with a key of its own; every one must be taken. */
const asAdmin = (page: Page, baseURL: string) => {
  const ask = async (method: string, path: string, data?: object) => {
    const answer = await page.request.fetch(`/api/v1${path}`, {
      method,
      headers: writing(baseURL),
      ...(data ? { data } : {}),
    });
    expect(answer.ok(), `${method} ${path}: ${answer.status()}`).toBe(true);
    return (await answer.json().catch(() => ({}))) as Record<string, unknown>;
  };
  const one = async (path: string, name: string) => {
    const { items } = (await ask("GET", path)) as {
      items: Record<string, unknown>[];
    };
    const found = items.find((item) => item.name === name);
    if (!found) throw new Error(`${path} has no ${name}`);
    return found;
  };
  return { ask, one };
};

test("WEB-E2E-374 what New task was opened with goes away before Send: the text stays, the page says what is gone, and it goes out once", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(budget(4, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const { ask, one } = asAdmin(page, baseURL);
  const colleague = await account(page, browser, baseURL, "newcomer");
  const theirs = colleague.page;
  const TEXT = "Say that you are here.";
  const composer = theirs.getByRole("form", { name: "Message composer" });
  const tasks = async () => {
    const listed = await theirs.request.get("/api/v1/conversations?limit=100");
    return ((await listed.json()) as { items: unknown[] }).items.length;
  };
  /** Sends what stands ready: refused in `words`, the text still in the box, and no task made of it. */
  const refused = async (words: string | RegExp) => {
    const before = await tasks();
    await box(theirs).press("Enter");
    await expect(theirs.getByText(words).first()).toBeVisible();
    await expect(box(theirs)).toHaveValue(TEXT);
    expect(new URL(theirs.url()).pathname).not.toMatch(/^\/c\//);
    expect(await tasks()).toBe(before);
    return before;
  };
  /** Sends it again: one task more, whose agent answers. */
  const goes = async (before: number) => {
    await expect(theirs.getByRole("button", { name: "Send" })).toBeEnabled();
    await box(theirs).press("Enter");
    await expect(theirs).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
    await done(theirs);
    await expect(theirs.getByText("I am here.")).toBeVisible();
    expect(await tasks()).toBe(before + 1);
  };
  const choose = async (kind: string, name: RegExp) => {
    await theirs
      .getByRole("button", { name: new RegExp(`^${kind}: `) })
      .click();
    await theirs.getByRole("menuitemradio", { name }).click();
  };
  try {
    await test.step("the model", async () => {
      const local = await one("/admin/routes", "local");
      if (typeof local.key_ref === "string")
        await allowKey(page, local.key_ref, "spare");
      await ask("PUT", "/admin/routes/spare", {
        base_url: local.base_url,
        auth: local.auth,
        key_ref: local.key_ref,
        protocol: local.protocol,
        model: local.model,
        display_name: "Spare model",
      });
      // A task that works with it already, and New task with it chosen.
      await theirs.goto("/");
      await choose("Model", /^Spare model/);
      await box(theirs).fill(TEXT);
      await goes(await tasks());
      const open = theirs.url();
      await theirs.goto("/");
      await choose("Model", /^Spare model/);
      await box(theirs).fill(TEXT);
      const spare = await one("/admin/routes", "spare");
      await ask(
        "DELETE",
        `/admin/routes/spare?version=${String(spare.version)}`,
      );
      const before = await refused(
        "This model isn't there any more. Choose another model.",
      );
      await theirs.getByRole("button", { name: /^Model: / }).click();
      await expect(
        theirs.getByRole("menuitemradio", { name: /^Spare model/ }),
      ).toHaveCount(0);
      await theirs.getByRole("menuitemradio").first().click();
      await goes(before);

      await theirs.goto(open);
      await say(theirs, TEXT);
      await expect(
        theirs
          .getByText(/This task's model was deleted\. Choose another model/)
          .first(),
      ).toBeVisible();
      await expect(box(theirs)).toHaveValue(TEXT);
      await theirs.getByRole("button", { name: /^Model: / }).click();
      await theirs.getByRole("menuitemradio").first().click();
      await box(theirs).press("Enter");
      await expect(theirs.getByText("I am here.")).toHaveCount(2);
      await done(theirs);
    });

    await test.step("the environment", async () => {
      const minimal = await one("/admin/templates", "minimal");
      const { name, image, capabilities, display_name, version } = minimal;
      const put = (enabled: boolean, at: unknown) =>
        ask("PUT", `/admin/templates/${String(name)}`, {
          display_name,
          image,
          capabilities,
          enabled,
          version: at,
        });
      await theirs.goto("/");
      await choose("Environment", new RegExp(`^${String(display_name)}`));
      await box(theirs).fill(TEXT);
      await put(false, version);
      try {
        const before = await refused(
          /This environment is no longer available. Choose another environment\./,
        );
        await theirs.getByRole("button", { name: /^Environment: / }).click();
        await theirs.getByRole("menuitemradio").first().click();
        await goes(before);
      } finally {
        await put(true, (await one("/admin/templates", "minimal")).version);
      }
    });

    await test.step("the share", async () => {
      const NAME = "Shared desk";
      await workspace(page, NAME);
      const dialog = await share(page, NAME, colleague.email);
      await theirs.goto("/");
      await addFromPlus(theirs, "Workspace…");
      await theirs
        .getByRole("menuitemradio", { name: new RegExp(`^${NAME}`) })
        .click();
      await box(theirs).fill(TEXT);
      await dialog
        .getByRole("button", { name: `Remove ${colleague.email}` })
        .click();
      await expect(dialog.getByText(colleague.email)).toHaveCount(0);
      const before = await refused(
        /You can no longer edit this workspace, so this task can't run here\. Ask the workspace's owner for Can edit\./,
      );
      await composer
        .getByRole("button", { name: /^Remove (the )?workspace/i })
        .click();
      await goes(before);
    });
  } finally {
    await colleague.context.close();
  }
});
