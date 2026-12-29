import { randomUUID } from "node:crypto";
import { readFile, writeFile } from "node:fs/promises";

import { expect, type Page } from "@playwright/test";

import { afterStart } from "./stack-start";

// What the two files of the everyday suite share (WEB-E2E-293 to 301; deploy/tests/demo_everyday.py). The scripted
// model answers by the phrase in a task's first message (deploy/tests/fixtures/everyday.json).

/** The suite's installation runs its tasks in microVMs (`demo.py --suite everyday --backend firecracker`). */
export const MICROVM = process.env.TQA_STACK_BACKEND === "firecracker";
export const writing = (baseURL: string) => ({
  "Idempotency-Key": randomUUID(),
  Origin: baseURL,
});
export const box = (page: Page) =>
  page.getByRole("textbox", { name: "Message", exact: true });
export const status = (page: Page) => page.getByLabel("Run status");
export const mine = (page: Page) =>
  page.getByRole("article", { name: "Your message" });
export const waiting = (page: Page) =>
  page.getByRole("list", { name: "Messages waiting for the agent" });
export const notSent = (page: Page) =>
  page.getByRole("list", { name: "Other turns for the agent" });
export const taskOf = (page: Page) =>
  new URL(page.url()).pathname.split("/").at(-1) ?? "";

export async function say(page: Page, text: string) {
  await box(page).fill(text);
  await box(page).press("Enter");
}
/** A new task on `route`, made by the API and opened. */
export async function task(
  page: Page,
  baseURL: string,
  title: string,
  route = "local",
) {
  const made = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title, model_route: route },
  });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  await page.goto(`/c/${id}`);
  await expect(box(page)).toBeEnabled();
  return id;
}
export async function working(page: Page) {
  await expect(status(page)).toHaveText(/^Working…/, {
    timeout: afterStart(30_000),
  });
}
export async function done(page: Page, runMs = 60_000) {
  await expect(status(page)).toHaveText(/^Done/, {
    timeout: afterStart(runMs),
  });
}
/** What the gateway says became of the messages that waited in a task, oldest first. */
export async function fates(page: Page, id: string) {
  const answer = await page.request.get(
    `/api/v1/conversations/${id}/messages/queued`,
  );
  expect(answer.status()).toBe(200);
  const { items } = (await answer.json()) as { items: { state: string }[] };
  return items.map(({ state }) => state);
}
/** Keeps a task's id for the driver, which reads the gateway's own record of its runs (demo_everyday.EXPECTED). */
export async function keep(name: string, id: string) {
  const file = process.env.TQA_STACK_RESULT;
  if (!file) return;
  const kept = await readFile(file, "utf8").catch(() => "{}");
  await writeFile(
    file,
    JSON.stringify({ ...(JSON.parse(kept) as object), [name]: id }),
    { mode: 0o600 },
  );
}
/** Sets an administrator's limit; the answer puts it back. */
export async function limit(
  page: Page,
  baseURL: string,
  key: string,
  value: number,
) {
  const listed = await page.request.get("/api/v1/admin/limits");
  expect(listed.ok()).toBe(true);
  const { items } = (await listed.json()) as {
    items: { key: string; version: number }[];
  };
  const found = items.find((item) => item.key === key);
  if (!found) throw new Error(`The gateway lists no ${key}`);
  const set = await page.request.put(`/api/v1/admin/limits/${key}`, {
    headers: writing(baseURL),
    data: { value, version: found.version },
  });
  expect(set.ok(), `set ${key} to ${String(value)}`).toBe(true);
  const { version } = (await set.json()) as { version: number };
  return async () => {
    const reset = await page.request.delete(
      `/api/v1/admin/limits/${key}?version=${String(version)}`,
      { headers: writing(baseURL) },
    );
    expect(reset.ok(), `reset ${key}`).toBe(true);
  };
}
