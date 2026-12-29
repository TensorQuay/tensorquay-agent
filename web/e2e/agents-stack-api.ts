import { randomUUID } from "node:crypto";
import { readFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, type Page } from "@playwright/test";

import { afterStart, scaled } from "./stack-start";

// What the agent-team stack specs share (agents-stack.spec.ts, agents-edges-stack.spec.ts): the team and its
// events as the person's API reads them, the edge cases' leads, and stopping every team a test started.

export type Team = {
  state: string;
  stop_reason: string | null;
  lead: { id: string; read_seq: number; unread: number };
  waiting_for_you: { seq: number } | null;
  helpers: { conversation: string; name: string }[];
};

/**
 * Every lead a test starts, so its team is stopped after the test whatever happened: a team left running holds slots,
 * and the next test's lead then waits for one and never starts its helpers (the first edge run, 7 Oct).
 */
export const started: string[] = [];

export async function stopStarted(page: Page, baseURL: string | undefined) {
  for (const lead of started.splice(0)) {
    const now = await team(page, lead).catch(() => null);
    if (!baseURL || !now || now.state === "ended") continue;
    await page.request
      .post(`/api/v1/conversations/${lead}/team/stop`, {
        headers: writing(baseURL),
      })
      .catch(() => undefined);
  }
}

/** Headers for a write from the page's own origin. */
export const writing = (baseURL: string) => ({
  "Idempotency-Key": randomUUID(),
  Origin: baseURL,
});

export async function team(page: Page, lead: string): Promise<Team | null> {
  const response = await page.request.get(`/api/v1/conversations/${lead}/team`);
  if (response.status() === 404) return null;
  expect(response.status()).toBe(200);
  return (await response.json()) as Team;
}

/** Every event of `task`'s journal, in order: page after page (a page holds at most 1000). */
export async function events(page: Page, task: string) {
  type Frame = {
    seq: number;
    event?: { type: string; lead_brief?: unknown; content?: string };
  };
  const frames: Frame[] = [];
  for (;;) {
    const after = frames.at(-1)?.seq ?? 0;
    const response = await page.request.get(
      `/api/v1/conversations/${task}/events?limit=1000&after=${after}`,
    );
    expect(response.ok()).toBe(true);
    const { items } = (await response.json()) as { items: Frame[] };
    frames.push(...items);
    if (items.length < 1000) break;
  }
  return frames.flatMap((frame) => (frame.event ? [frame.event] : []));
}

/** A file in `task`'s workspace, as the Files panel reads it. */
export async function fileText(page: Page, task: string, path: string) {
  const response = await page.request.get(
    `/api/v1/conversations/${task}/files/content?path=${encodeURIComponent(path)}`,
  );
  expect(response.status(), path).toBe(200);
  return ((await response.json()) as { text: string | null }).text;
}

/** Sets an administrator's limit for the test and returns how to put it back (a reset names the version it read). */
export async function limit(
  page: Page,
  baseURL: string,
  key: string,
  value: number,
) {
  const listed = await page.request.get("/api/v1/admin/limits");
  expect(listed.ok()).toBe(true);
  const found = (
    (await listed.json()) as { items: { key: string; version: number }[] }
  ).items.find((item) => item.key === key);
  if (!found) throw new Error(`The gateway lists no ${key}`);
  const set = await page.request.put(`/api/v1/admin/limits/${key}`, {
    headers: writing(baseURL),
    data: { value, version: found.version },
  });
  expect(set.ok(), `set ${key} to ${value}`).toBe(true);
  const { version } = (await set.json()) as { version: number };
  return async () => {
    const reset = await page.request.delete(
      `/api/v1/admin/limits/${key}?version=${version}`,
      { headers: writing(baseURL) },
    );
    expect(reset.ok(), `reset ${key}`).toBe(true);
  };
}

/** Waits for `name` among the driver's markers, bounded and scaled; a missing one fails naming it. */
export async function marker(name: string, failed: string) {
  const directory = process.env.TQA_AGENTS_MARKERS ?? "";
  if (!directory) throw new Error("The driver must supply TQA_AGENTS_MARKERS");
  const bound = scaled(240_000);
  const started = Date.now();
  for (;;) {
    const failure = await readFile(join(directory, failed), "utf8").catch(
      () => null,
    );
    if (failure !== null)
      throw new Error(`The driver wrote ${failed}: ${failure}`);
    if (await readFile(join(directory, name), "utf8").catch(() => null)) return;
    if (Date.now() - started > bound)
      throw new Error(`Marker ${name} missing after ${bound / 1000} s`);
    await new Promise((resolve) => setTimeout(resolve, 250));
  }
}

// The edge cases (E2E-AGENTS-021..025, the Product Owner's acceptance bar of 7 Oct, point 2), each a lead of its own
// whose person's message holds the EDGE- phrase that picks its script in agents.json. Helpers named "holder-…" hold
// every reply for ten minutes, so they stay working until stopped, deleted or restarted; "ghost" has no script, so the
// fake model refuses it and its run fails. Every case stops its team at the end, so held helpers never keep a slot.
export type EdgeHelper = { conversation: string; name: string; state: string };

/** Starts a leadId with `phrase` in its person's message, as a person would, and returns its id. */
export async function edgeLead(page: Page, baseURL: string, phrase: string) {
  const created = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title: phrase, model_route: "local" },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  started.push(id);
  const sent = await page.request.post(`/api/v1/conversations/${id}/messages`, {
    headers: writing(baseURL),
    data: { text: `${phrase}.`, attachments: [] },
  });
  expect(sent.ok()).toBe(true);
  return id;
}

/** Each helper's state, by name, as the team route says it. */
export async function helperStates(
  page: Page,
  leadId: string,
): Promise<Record<string, string>> {
  const response = await page.request.get(
    `/api/v1/conversations/${leadId}/team`,
  );
  if (response.status() === 404) return {};
  expect(response.status()).toBe(200);
  const { helpers } = (await response.json()) as { helpers: EdgeHelper[] };
  return Object.fromEntries(
    helpers.map((helper): [string, string] => [helper.name, helper.state]),
  );
}

/**
 * Each helper's state once its first run has started; before that, the state with "no run yet" behind it. A new helper
 * reads "working" for a moment, then waits for its machine, so "working" alone can be met before it works at all. The
 * runs are read before the states, so each state is one from after its helper's run began.
 */
export async function helpersOnceStarted(
  page: Page,
  leadId: string,
): Promise<Record<string, string>> {
  const started = new Set<string>();
  for (const helper of (await team(page, leadId))?.helpers ?? []) {
    const seen = await events(page, helper.conversation);
    if (seen.some((event) => event.type === "run.started"))
      started.add(helper.name);
  }
  return Object.fromEntries(
    Object.entries(await helperStates(page, leadId)).map(
      ([name, state]): [string, string] => [
        name,
        started.has(name) ? state : `${state}, no run yet`,
      ],
    ),
  );
}

/** Stops the team if it still runs (each case's end), and waits for it to have ended. */
export async function stopIfRunning(
  page: Page,
  baseURL: string,
  leadId: string,
) {
  const now = await team(page, leadId);
  if (!now || now.state === "ended") return;
  const stopped = await page.request.post(
    `/api/v1/conversations/${leadId}/team/stop`,
    { headers: writing(baseURL) },
  );
  expect(stopped.ok(), "stop the team").toBe(true);
  await expect
    .poll(async () => (await team(page, leadId))?.state, {
      timeout: afterStart(60_000),
    })
    .toBe("ended");
}

/** The task list's region and a lead's row in it. */
export function leadRow(page: Page, leadId: string) {
  // By the task's address, not its title: two suites' teams may share a title (WEB-E2E-062 and E2E-AGENTS-021).
  return page
    .getByRole("region", { name: "Tasks", exact: true })
    .getByRole("link")
    .and(page.locator(`[href="/c/${encodeURIComponent(leadId)}"]`));
}
