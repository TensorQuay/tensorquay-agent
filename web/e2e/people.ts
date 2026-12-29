import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, type Browser, type Page } from "@playwright/test";

import { writing } from "./everyday";
import { scaled } from "./stack-start";

// What the files of the people suite share (WEB-E2E-303 to 309; deploy/tests/demo_people.py).

/** An account of its own, invited and joined through the public API, in a browser of its own. */
export async function account(
  admin: Page,
  browser: Browser,
  baseURL: string,
  name: string,
) {
  const email = `${name}@example.invalid`;
  const password = `synthetic-${name}-${String(Date.now())}`;
  const invited = await admin.request.post("/api/v1/invitations", {
    headers: writing(baseURL),
    data: { email, role: "member" },
  });
  expect(invited.status()).toBe(201);
  const { token } = (await invited.json()) as { token: string };
  const context = await browser.newContext({ baseURL });
  const joined = await context.request.post("/api/v1/invitations/accept", {
    headers: { Origin: baseURL },
    data: { token, password },
  });
  expect(joined.ok()).toBe(true);
  return { email, password, context, page: await context.newPage() };
}

/** Keeps what one story leaves for the driver (demo_people.verify_result). */
export async function leave(name: string, story: object) {
  const file = process.env.TQA_STACK_RESULT;
  if (!file) return;
  const kept = await readFile(file, "utf8").catch(() => "{}");
  await writeFile(
    file,
    JSON.stringify({ ...(JSON.parse(kept) as object), [name]: story }),
    { mode: 0o600 },
  );
}

/** Tells the scripted model the id of the channel its story `name` is about; the driver restarts it. */
export async function scripted(name: "answers" | "files", id: string) {
  const folder = process.env.TQA_PEOPLE_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_PEOPLE_MARKERS");
  await mkdir(folder, { recursive: true });
  await rm(join(folder, "channel-ready"), { force: true });
  const partial = join(folder, "channel-asked.partial");
  await writeFile(partial, JSON.stringify({ name, id }));
  await rename(partial, join(folder, "channel-wanted"));
  const read = (file: string) =>
    readFile(join(folder, file), "utf8").catch(() => null);
  await expect
    .poll(async () => (await read("channel-failed")) ?? read("channel-ready"), {
      timeout: scaled(120_000),
    })
    .toBe(name);
}

/** A new channel of the signed-in person, made on the page and open there. */
export async function channel(page: Page, name: string) {
  await page.goto("/channels");
  await page.getByRole("button", { name: "New channel" }).first().click();
  const dialog = page.getByRole("dialog", { name: "New channel" });
  await dialog
    .getByLabel("What's this channel for?")
    .fill(`${name}. What the shop needs to know.`);
  await dialog.getByRole("button", { name: "Create channel" }).click();
  await expect(page.getByRole("heading", { level: 1, name })).toBeVisible();
  return new URL(page.url()).pathname.split("/").at(-1) ?? "";
}

/** Adds the person with `email` and the agent of the task titled `task`, from the channel's Members. */
export async function members(page: Page, email: string, task: string) {
  await page
    .getByRole("region", { name: "Channel header" })
    .getByRole("button", { name: /^Members/ })
    .click();
  await page.getByRole("button", { name: "Add", exact: true }).click();
  const search = page.getByRole("combobox", { name: "Add to the channel" });
  await search.fill(task);
  await page.getByRole("option", { name: new RegExp(task) }).click();
  await page.getByRole("button", { name: "Add to the channel" }).click();
  await expect(page.getByRole("status")).toContainText(`Added ${task}.`);
  await search.fill(email);
  await search.press("Enter");
  await expect(page.getByRole("status")).toContainText(`Added ${email}.`);
}

/** The sandboxes the installation has for these tasks, as an administrator is told. */
export async function sandboxes(admin: Page, task: string) {
  const answer = await admin.request.get("/api/v1/admin/sandboxes");
  expect(answer.status()).toBe(200);
  const { items } = (await answer.json()) as {
    items: { conversation_id: string }[];
  };
  return items.filter((item) => item.conversation_id === task).length;
}
