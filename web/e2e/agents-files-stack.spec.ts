import { mkdir, readFile, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import {
  edgeLead,
  events,
  fileText,
  helperStates,
  marker,
  stopStarted,
  team,
  writing,
} from "./agents-stack-api";
import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// What becomes of files between a lead and its helpers, on the agents stack suite (FILES- scripts in
// deploy/tests/fixtures/agents.json): turns on the lead's own files (E2E-AGENTS-042), a fresh copy (E2E-AGENTS-043),
// a deleted lead (E2E-AGENTS-044), many and large files handed back (E2E-AGENTS-045), a restart while copies are made
// (E2E-AGENTS-046) and three copies of 2 GB (E2E-AGENTS-047, only when TQA_STACK_BIG_COPIES is 1). It runs before agents-stack.spec.ts (name order), so E2E-AGENTS-020 stays last.
test.skip(
  process.env.TQA_STACK_SUITE !== "agents",
  "Requires the agents stack suite",
);

test.afterEach(async ({ page, baseURL }) => {
  await stopStarted(page, baseURL);
});

const results = async (page: Page, task: string) =>
  (await events(page, task))
    .filter((event) => event.type === "tool.result")
    .map((event) => event.content?.trim() ?? "");

/** The conversation of the lead's helper `name`. */
async function helper(page: Page, leadId: string, name: string) {
  const found = (await team(page, leadId))?.helpers.find(
    (each) => each.name === name,
  );
  if (!found) throw new Error(`The team lists no ${name}`);
  return found.conversation;
}

async function workspaceOf(page: Page, task: string) {
  const response = await page.request.get(`/api/v1/conversations/${task}`);
  expect(response.status()).toBe(200);
  return ((await response.json()) as { workspace_id: string }).workspace_id;
}

async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await mkdir(directory, { recursive: true });
  await page.screenshot({ path: join(directory, `${name}.png`) });
}

test("E2E-AGENTS-042 two helpers write into the lead's files: one after the other, and the second reads the first's lines", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(3, 300_000));
  await bootstrap(page);
  const leadId = await edgeLead(
    page,
    baseURL,
    "FILES-A two helpers write into my files in turn",
  );
  // Each writes a line, works for six seconds and writes another: side by side, their lines would mix.
  const story = async () =>
    ((await fileText(page, leadId, "story.txt").catch(() => null)) ?? "")
      .trim()
      .split("\n");
  await expect
    .poll(async () => (await story()).length, { timeout: afterStart(240_000) })
    .toBe(5);
  const lines = await story();
  const first = lines[1] === "one begins" ? "one" : "two";
  const second = first === "one" ? "two" : "one";
  expect(lines).toEqual([
    "the lead begins",
    `${first} begins`,
    `${first} ends`,
    `${second} begins`,
    `${second} ends`,
  ]);
  // What each found when its turn came.
  const found = async (name: string) =>
    (await results(page, await helper(page, leadId, `turn-${name}`)))[0];
  expect(await found(first)).toBe("the lead begins");
  expect(await found(second)).toBe(
    `the lead begins\n${first} begins\n${first} ends`,
  );
  // Both reports reach the lead.
  await expect
    .poll(async () => (await results(page, leadId)).join("\n"), {
      timeout: afterStart(120_000),
    })
    .toMatch(/Turn (one|two) is written\.[^]*Turn (one|two) is written\./);
});

test("E2E-AGENTS-043 a helper brought back with a fresh copy: the lead's files as they are now, and what it hadn't reported is gone", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(4, 300_000));
  await bootstrap(page);
  const leadId = await edgeLead(
    page,
    baseURL,
    "FILES-B a helper starts again from a fresh copy",
  );
  const ended = (round: number) =>
    expect
      .poll(
        async () => {
          const now = (await team(page, leadId)) as
            (Awaited<ReturnType<typeof team>> & { round: number }) | null;
          return now ? `${now.round} ${now.state}` : null;
        },
        { timeout: afterStart(240_000) },
      )
      .toBe(`${round} ended`);
  await ended(1);
  const redo = await helper(page, leadId, "redo");
  const before = await workspaceOf(page, redo);
  expect(await fileText(page, redo, "draft.txt")).toBe("unreported\n");
  expect(await fileText(page, leadId, "uploads/redo-result.txt")).toBe(
    "reported\n",
  );

  const sent = await page.request.post(
    `/api/v1/conversations/${leadId}/messages`,
    {
      headers: writing(baseURL),
      data: {
        text: "I changed the plan. Start again from it.",
        attachments: [],
      },
    },
  );
  expect(sent.ok()).toBe(true);
  await ended(2);
  // The same helper, on the lead's files as they are now: the new plan, the file it had handed back, none of its own.
  expect(await helper(page, leadId, "redo")).toBe(redo);
  expect(await results(page, redo)).toContain(
    "the second plan\nreported\nmy old files are gone",
  );
  // The lead was told of the loss.
  expect((await results(page, leadId)).join("\n")).toContain(
    "a fresh copy of your files; its unreported changes were discarded",
  );
  // The old copy itself goes, and the lead's own files are untouched.
  expect(await workspaceOf(page, redo)).not.toBe(before);
  await expect
    .poll(
      async () =>
        (await page.request.get(`/api/v1/workspaces/${before}`)).status(),
      { timeout: afterStart(60_000) },
    )
    .toBe(404);
  expect(await fileText(page, leadId, "plan.txt")).toBe("the second plan\n");
  await page.goto(`/c/${encodeURIComponent(leadId)}`);
  await expect(
    page.getByText("Round 2 started", { exact: true }),
  ).toBeVisible();
  await capture(page, "files-fresh-copy-lead");
});

test("E2E-AGENTS-044 a deleted lead: its helper and the helper's copy go, its own workspace stays with the file it took", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(4, 300_000));
  await bootstrap(page);
  const phrase = "FILES-C take a helper's list and keep it";
  const leadId = await edgeLead(page, baseURL, phrase);
  await page.goto(`/c/${encodeURIComponent(leadId)}`);
  await expect(page.getByText("I took giver's list.")).toBeVisible({
    timeout: afterStart(240_000),
  });
  const giver = await helper(page, leadId, "giver");
  const [own, copy] = [
    await workspaceOf(page, leadId),
    await workspaceOf(page, giver),
  ];
  expect(copy).not.toBe(own);

  await page
    .getByRole("region", { name: "Task", exact: true })
    .getByRole("button", { name: `More actions for ${phrase}`, exact: true })
    .click();
  await page.getByRole("menuitem", { name: "Delete task" }).click();
  const dialog = page.getByRole("dialog");
  await expect(dialog).toContainText("The files in its workspace stay.");
  await expect(dialog).toContainText("Its helper giver is deleted with it.");
  await capture(page, "files-delete-lead");
  await dialog.getByRole("button", { name: "Delete task" }).click();
  for (const gone of [
    `conversations/${leadId}`,
    `conversations/${giver}`,
    `workspaces/${copy}`,
  ])
    await expect
      .poll(async () => (await page.request.get(`/api/v1/${gone}`)).status(), {
        message: gone,
        timeout: afterStart(60_000),
      })
      .toBe(404);

  // The person starts another task on the workspace that stayed.
  const made = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title: "After the lead", model_route: "local", workspace_id: own },
  });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  expect(await fileText(page, id, "own.txt")).toBe("mine\n");
  expect(await fileText(page, id, "uploads/giver-list.txt")).toBe("oak, ash\n");
  const missing = await page.request.get(
    `/api/v1/conversations/${id}/files/content?path=notes.txt`,
  );
  expect(missing.status(), "what it hadn't handed back").toBe(404);
});

test("E2E-AGENTS-045 300 files and one of 200 MB handed back within the limits: every byte arrives, and nothing is replaced", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(4, 420_000));
  await bootstrap(page);
  const leadId = await edgeLead(
    page,
    baseURL,
    "FILES-D take 300 files and one of 200 MB",
  );
  await page.goto(`/c/${encodeURIComponent(leadId)}`);
  await expect(page.getByText("Everything packer made is here.")).toBeVisible({
    timeout: afterStart(360_000),
  });
  // A report takes 32 files of 25 MiB at most. More, or a larger one, is refused and reaches nobody, and the helper goes on.
  const packer = await results(page, await helper(page, leadId, "packer"));
  expect(packer[0]).toBe("300");
  expect(packer[1], "33 files").toContain("at most 32 items allowed");
  expect(packer[2], "200 MB").toContain("big.bin");
  expect(packer[2], "200 MB").toContain("at most 25 MB a file");
  expect(packer[3]).toBe("9");
  expect(packer[4]).toContain("Sent to your lead");
  // The lead's own file of a taken name is as it was; the helper's came beside it.
  const lead = await results(page, leadId);
  const placed = lead.find((each) => each.includes("Placed 11 files")) ?? "";
  expect(placed).toContain("big-03 as uploads/packer-big-03-2");
  expect(lead.find((each) => each.includes("files whole"))).toBe(
    "300 files whole\nbig.bin: OK\n209715200\nthe lead has this name already",
  );
});

test("E2E-AGENTS-046 a gateway restart while two helpers' copies are made: a copy that was cut says so once, and started again they work", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(5, 480_000));
  await bootstrap(page);
  // A helper that never started gives its place back: three places are enough for the four.
  const leadId = await edgeLead(
    page,
    baseURL,
    "FILES-E copy my files while the server restarts",
  );
  await expect
    .poll(async () => Object.keys(await helperStates(page, leadId)).sort(), {
      timeout: afterStart(180_000),
      intervals: [100],
    })
    .toEqual(["copier-one", "copier-two"]);
  const markers = process.env.TQA_AGENTS_MARKERS ?? "";
  await rm(join(markers, "restarted"), { force: true });
  await writeFile(join(markers, "restart-wanted"), "while copies are made");
  await marker("restarted", "restart-failed");
  await bootstrap(page);
  const sums = await fileText(page, leadId, "sums");

  // Started again, both work on whole copies.
  const state = async (name: string) =>
    (await helperStates(page, leadId))[name];
  for (const name of ["copier-three", "copier-four"])
    await expect
      .poll(() => state(name), {
        message: name,
        timeout: afterStart(300_000),
      })
      .toBe("done");
  await expect
    .poll(async () => (await results(page, leadId)).join("\n"), {
      timeout: afterStart(120_000),
    })
    .toMatch(/The files are whole\.[^]*The files are whole\./);

  // Of the first two, each has its files or was said to have none, never both, and never twice. One copy goes at a time,
  // so the second still waited when the server stopped.
  const cut =
    "the server restarted while the lead task's files were copied; start it again";
  const told = (await results(page, leadId)).join("\n").split(cut).length - 1;
  const states = await helperStates(page, leadId);
  const failed = ["copier-one", "copier-two"].filter(
    (name) => states[name] === "failed",
  );
  expect(states["copier-two"], "the copy that waited").toBe("failed");
  expect(told, "once for each copy that was cut").toBe(failed.length);
  for (const name of Object.keys(states)) {
    const kept = await events(page, await helper(page, leadId, name));
    const works = !failed.includes(name);
    expect(
      kept.filter((event) => event.type === "run.started").length,
      `${name}'s runs`,
    ).toBe(works ? 1 : 0);
    if (works)
      expect((await results(page, await helper(page, leadId, name)))[0]).toBe(
        "big.bin: OK\n40000",
      );
  }
  expect(await fileText(page, leadId, "sums"), "the lead's own").toBe(sums);
});

test("E2E-AGENTS-047 three helpers with a copy each of a 2 GB workspace: every copy whole, and the gateway stays up", async ({
  page,
  baseURL,
}) => {
  test.skip(
    process.env.TQA_STACK_BIG_COPIES !== "1",
    "TQA_STACK_BIG_COPIES=1 runs it: it needs 8 GB of disk for some minutes",
  );
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  test.setTimeout(budget(4, 900_000));
  await bootstrap(page);
  const markers = process.env.TQA_AGENTS_MARKERS ?? "";
  await writeFile(join(markers, "watch-wanted"), "three copies of 2 GB");
  await marker("watching", "watch-failed");
  const leadId = await edgeLead(
    page,
    baseURL,
    "FILES-F give three helpers a copy each of 2 GB",
  );
  const names = ["carrier-one", "carrier-three", "carrier-two"];
  await expect
    .poll(() => helperStates(page, leadId), {
      timeout: afterStart(840_000),
      intervals: [1_000],
    })
    .toEqual(Object.fromEntries(names.map((name) => [name, "done"])));
  await writeFile(join(markers, "watch-over"), "all three are done");
  await marker("watched", "watch-failed");
  const told = await readFile(join(markers, "watched"), "utf8");
  console.log(`E2E-AGENTS-047 the gateway: ${told}`);

  for (const name of names) {
    const own = await helper(page, leadId, name);
    // One file of 1.5 GB and 5,000 small ones, each with the sum it was made with.
    expect((await results(page, own))[0], name).toBe("whole\n5000\n1500000000");
    expect(await workspaceOf(page, own), `${name}'s own copy`).not.toBe(
      await workspaceOf(page, leadId),
    );
  }
  const gateway = JSON.parse(told) as {
    same: boolean;
    oomKills: number;
    limit: number;
  };
  expect(gateway.limit, "the installed limit").toBe(512 * 1024 * 1024);
  expect(gateway.same, "the same container, never started again").toBe(true);
  expect(gateway.oomKills).toBe(0);
});
