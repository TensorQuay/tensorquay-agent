import { expect, test, type Page } from "@playwright/test";

import {
  edgeLead,
  type EdgeHelper,
  events,
  fileText,
  helperStates,
  leadRow,
  limit,
  stopIfRunning,
  stopStarted,
  team,
  writing,
} from "./agents-stack-api";
import { box, mine, say, status } from "./everyday";
import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// What a person sees and does with one helper, on the real stack with the scripted model (deploy/tests/fixtures/
// agents.json): written to after it failed, started from a profile, stuck, out of time, and waiting for a lead that watches. Each had only the server's
// own tests (the function lists of 27 Dec 2026).
test.skip(
  process.env.TQA_STACK_SUITE !== "agents",
  "Requires the agents stack suite",
);

test.afterEach(async ({ page, baseURL }) => {
  await stopStarted(page, baseURL);
});

const strip = (page: Page) => page.getByRole("region", { name: "Helpers" });
const open = (page: Page, id: string) =>
  page.goto(`/c/${encodeURIComponent(id)}`);

test("E2E-AGENTS-048 a person writes to a failed helper: it works again, and the lead is told what they wrote", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(4, 300_000));
  await bootstrap(page);
  const leadId = await edgeLead(
    page,
    baseURL,
    "EDGE-V a helper that breaks off and is written to",
  );
  await expect
    .poll(async () => (await helperStates(page, leadId)).mender, {
      timeout: afterStart(120_000),
    })
    .toBe("failed");
  await open(page, leadId);
  await strip(page).getByRole("link", { name: "mender: Failed" }).click();

  // On the helper's own page, as in any task; the line under the box says that the lead sees it.
  await expect(status(page)).toHaveText(/^Failed/);
  await expect(
    page.getByText("The lead task sees what you send here."),
  ).toBeVisible();
  const words = "Take the short list instead.";
  await expect(box(page)).toBeEnabled();
  await say(page, words);
  await expect(page.getByText("I mended the short list.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await expect(status(page)).toHaveText(/^Done/);
  await expect(mine(page).last()).toContainText(words);
  await expect
    .poll(async () => (await helperStates(page, leadId)).mender)
    .not.toBe("failed");

  await open(page, leadId);
  await expect(page.getByText(`told mender: ${words}`)).toBeVisible();
  await expect(
    strip(page).getByRole("link", { name: "mender: Failed" }),
  ).toHaveCount(0);
  await expect(leadRow(page, leadId)).not.toHaveAccessibleName(/failed$/, {
    timeout: afterStart(45_000),
  });
  await stopIfRunning(page, baseURL, leadId);
});

test("E2E-AGENTS-049 a helper starts from one of the person's profiles, in that profile's environment", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(3, 240_000));
  await bootstrap(page);
  const made = await page.request.post("/api/v1/profiles", {
    headers: writing(baseURL),
    data: {
      name: "legal-reviewer",
      display_name: "Legal reviewer",
      instructions: "Name the clause you rely on.",
      template: "minimal",
    },
  });
  expect(made.status()).toBe(201);
  const leadId = await edgeLead(
    page,
    baseURL,
    "EDGE-W a helper from my profile",
  );
  const helper = async () => {
    const now = await team(page, leadId);
    return now?.helpers.find((each) => each.name === "clause-reader");
  };
  await expect
    .poll(async () => Boolean(await helper()), {
      timeout: afterStart(120_000),
    })
    .toBe(true);
  const id = (await helper())?.conversation ?? "";
  const task = (await (
    await page.request.get(`/api/v1/conversations/${id}`)
  ).json()) as { template: string; profile?: { display_name: string } };
  expect(task.profile?.display_name).toBe("Legal reviewer");
  expect(task.template).toBe("minimal");
  await open(page, id);
  await expect(page.getByText("I reported to the lead.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await expect(status(page)).toHaveText(/^Done/);
  await stopIfRunning(page, baseURL, leadId);
});

test("E2E-AGENTS-050 a helper that doesn't move is said to be stuck, on the lead's page and in the list", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(3, 420_000));
  await bootstrap(page);
  const reset = await limit(
    page,
    baseURL,
    "agent_teams.member_stuck_minutes",
    1,
  );
  try {
    const leadId = await edgeLead(
      page,
      baseURL,
      "EDGE-X a helper that doesn't move",
    );
    await open(page, leadId);
    await expect(
      strip(page).getByRole("link", { name: "holder-still: Stuck" }),
    ).toBeVisible({ timeout: afterStart(240_000) });
    await expect(page.getByText("holder-still seems stuck.")).toBeVisible();
    await expect(leadRow(page, leadId)).toHaveAccessibleName(/1 stuck$/, {
      timeout: afterStart(45_000),
    });
    // Told once, and the helper isn't taken from its work for it.
    await expect(page.getByText("holder-still seems stuck.")).toHaveCount(1);
    expect((await team(page, leadId))?.state).toBe("running");
    await stopIfRunning(page, baseURL, leadId);
  } finally {
    await reset();
  }
});

test("E2E-AGENTS-051 a team whose time is up stops, and the page says why", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(3, 600_000));
  await bootstrap(page);
  // The least an administrator may set.
  const reset = await limit(page, baseURL, "agent_teams.deadline_minutes", 5);
  try {
    const leadId = await edgeLead(
      page,
      baseURL,
      "EDGE-Y a team whose time is up",
    );
    await expect
      .poll(async () => (await team(page, leadId))?.stop_reason ?? null, {
        timeout: afterStart(480_000),
        intervals: [5_000],
      })
      .toBe("deadline");
    await open(page, leadId);
    await expect(page.getByText("The team ran out of time.")).toBeVisible();
    const read = await page.request.get(`/api/v1/conversations/${leadId}/team`);
    const { helpers } = (await read.json()) as { helpers: EdgeHelper[] };
    expect(helpers.map(({ name, state }) => [name, state])).toEqual([
      ["holder-late", "stopped"],
    ]);
    // The lead isn't over: the person can write on.
    await expect(box(page)).toBeEnabled();
  } finally {
    await reset();
  }
});

/** The lead's notes.md, or null while nobody has written it. */
async function notes(page: Page, leadId: string) {
  const got = await page.request.get(
    `/api/v1/conversations/${leadId}/files/content?path=notes.md`,
  );
  return got.status() === 404 ? null : await got.text();
}

test("E2E-AGENTS-052 a lead that watches: the helper on its files waits and the lead is told, one with a copy works, and Stop watchers lets the first start", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(4, 300_000));
  await bootstrap(page);
  const leadId = await edgeLead(
    page,
    baseURL,
    "EDGE-Z a lead that watches while helpers work",
  );
  // The one with a copy does its work and reports, while the other hasn't begun.
  await expect
    .poll(async () => helperStates(page, leadId), {
      timeout: afterStart(180_000),
    })
    .toEqual({ indoor: "queued", outdoor: "done" });
  // Told as it started each: why the first can't begin and what helps, and nothing of the kind for the other.
  const answers = (await events(page, leadId))
    .filter((event) => event.type === "tool.result")
    .map((event) => event.content ?? "");
  const said = (name: string) =>
    answers.find((answer) => answer.startsWith(`Started helper ${name} `));
  expect(said("indoor")).toContain(
    "Helper indoor can't start while your watcher w1 runs",
  );
  expect(said("indoor")).toContain("workspace own_copy");
  expect(said("outdoor")).toBeDefined();
  expect(said("outdoor")).not.toContain("can't start");

  await open(page, leadId);
  await expect(page.getByText("Watching: 1")).toBeVisible();
  await expect(
    strip(page).getByRole("link", {
      name: "indoor: Waiting for its turn on the lead's files",
    }),
  ).toBeVisible();
  // It isn't a matter of time: with every turn of the lead's over it still waits, as long as the watcher runs.
  await page.waitForTimeout(20_000);
  expect((await helperStates(page, leadId)).indoor).toBe("queued");
  expect(await notes(page, leadId)).toBeNull();

  await page
    .getByRole("button", { name: "Stop watchers", exact: true })
    .click();
  await expect(
    page.getByText("Watcher w1 was stopped with Stop watchers."),
  ).toBeVisible();
  await expect
    .poll(async () => (await helperStates(page, leadId)).indoor, {
      timeout: afterStart(120_000),
    })
    .toBe("done");
  // It worked in the lead's own files; the other's line stayed in its copy.
  expect((await fileText(page, leadId, "notes.md"))?.trim()).toBe("indoor");
  await stopIfRunning(page, baseURL, leadId);
});
