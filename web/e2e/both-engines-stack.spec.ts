import { writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { openChoices } from "./choices";
import { chooseEnvironment } from "./environment";
import { done, say, writing } from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// One installation with Docker and microVMs, and a Desktop on offer, which runs only in Docker (ADR-0006).
test.skip(
  process.env.TQA_STACK_SUITE !== "both-engines",
  "Requires the both-engines stack suite",
);

type Backends = {
  default: string;
  version: number;
  firecracker: { ready: boolean };
  environments: { name: string; rootfs: string }[];
};
const VIEW = "/api/v1/admin/sandbox-backend";
async function backends(page: Page) {
  const answer = await page.request.get(VIEW);
  expect(answer.status()).toBe(200);
  return (await answer.json()) as Backends;
}
/** Where new workspaces run, as Settings › Environments saves it. */
async function runIn(page: Page, baseURL: string, backend: string) {
  const { version } = await backends(page);
  const saved = await page.request.put(VIEW, {
    headers: writing(baseURL),
    data: { default: backend, version },
  });
  expect(saved.status(), await saved.text()).toBe(200);
}
async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (directory)
    await page.screenshot({ path: join(directory, `${name}.png`) });
}

/** A task whose files are in a microVM, open and answered once; new workspaces run in Docker again. */
async function inMicroVm(page: Page, baseURL: string, title: string) {
  await signedIn(page);
  expect((await backends(page)).firecracker.ready).toBe(true);
  await runIn(page, baseURL, "firecracker");
  await expect
    .poll(
      async () =>
        (await backends(page)).environments.find(
          ({ name }) => name === "minimal",
        )?.rootfs,
      { timeout: scaled(600_000), intervals: [2_000] },
    )
    .toBe("ready");
  const made = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: { title, model_route: "local", template: "minimal" },
  });
  expect(made.status(), await made.text()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  await runIn(page, baseURL, "docker");

  await page.goto(`/c/${id}`);
  await say(page, "Are you there?");
  await expect(page.getByText("I am here.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  const listed = await page.request.get("/api/v1/admin/sandboxes");
  const { items } = (await listed.json()) as {
    items: { conversation_id: string; backend: string }[];
  };
  const ran = items
    .filter((item) => item.conversation_id === id)
    .map(({ backend }) => backend);
  expect(ran).toEqual(["firecracker"]);
  return { id, ran };
}

// The first of the file: no file system is built yet, as for each environment after an upgrade.
test("WEB-E2E-395 a message sent while its environment is built waits, and is answered in a microVM by itself", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 1_200_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const workstation = async () =>
    (await backends(page)).environments.find(
      ({ name }) => name === "workstation",
    )?.rootfs;
  expect(await workstation()).not.toBe("ready");
  await runIn(page, baseURL, "firecracker");
  const made = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: {
      title: "While it is built",
      model_route: "local",
      template: "workstation",
    },
  });
  expect(made.status(), await made.text()).toBe(201);
  const { id, backend } = (await made.json()) as {
    id: string;
    backend: string;
  };
  expect(backend).toBe("firecracker");
  await page.goto(`/c/${id}`);
  await say(page, "Are you there?");
  const waits = page.locator(".run-sentence", {
    hasText:
      "Preparing this environment. Your message goes as soon as it's ready.",
  });
  await expect(waits).toBeVisible({ timeout: scaled(30_000) });
  await capture(page, "waits-for-the-build");
  // Nobody presses anything.
  const refused = page.getByText(/couldn.t be started|Not sent/);
  await expect(page.getByText("I am here.").or(refused).first()).toBeVisible({
    timeout: scaled(600_000),
  });
  await expect(refused).toHaveCount(0);
  await done(page);
  await expect(waits).toHaveCount(0);
  expect(await workstation()).toBe("ready");
  await capture(page, "answered-after-the-build");
  await runIn(page, baseURL, "docker");
});

test("WEB-E2E-392 a task whose files are in a microVM is not switched to a Desktop, says why, and goes on", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 1_200_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const { ran } = await inMicroVm(page, baseURL, "In a microVM");

  await chooseEnvironment(page, "Desktop");
  await page.getByRole("button", { name: "Switch to Desktop" }).click();
  await expect(
    page.getByText(
      /A Desktop can.t run in this task: Desktops run only in Docker/,
    ),
  ).toBeVisible({ timeout: scaled(30_000) });
  await capture(page, "desktop-refused");
  await page.keyboard.press("Escape");
  await openChoices(page);
  await expect(
    page.getByRole("button", { name: "Environment: Minimal" }),
  ).toBeVisible();
  // The stored one too, not only what this page shows.
  await page.reload();
  await openChoices(page);
  await expect(
    page.getByRole("button", { name: "Environment: Minimal" }),
  ).toBeVisible();
  await say(page, "And now?");
  await expect(page.getByText("Still here.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  const file = process.env.TQA_STACK_RESULT;
  if (file) await writeFile(file, JSON.stringify({ ran }), { mode: 0o600 });
});

// Its environment stands until its next start, whatever an administrator changes meanwhile.
test("WEB-E2E-393 a task that runs in a microVM is answered while its environment is made a Desktop", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 1_200_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await inMicroVm(page, baseURL, "Runs on");
  const LIST = "/api/v1/admin/templates";
  const all = async () => {
    const listed = await page.request.get(LIST);
    expect(listed.status()).toBe(200);
    return ((await listed.json()) as { items: Template[] }).items;
  };
  const before = await all();
  const named = (name: string) => {
    const found = before.find((item) => item.name === name);
    if (!found) throw new Error(`no environment ${name}`);
    return found;
  };
  const [minimal, desktop] = [named("minimal"), named("desktop")];
  const write = async (of: Template, version: number) => {
    const saved = await page.request.put(`${LIST}/minimal`, {
      headers: writing(baseURL),
      data: {
        display_name: "Minimal",
        image: of.image,
        capabilities: of.capabilities,
        enabled: true,
        version,
      },
    });
    expect(saved.ok(), await saved.text()).toBe(true);
    return ((await saved.json()) as Template).version;
  };
  await write(desktop, minimal.version);
  try {
    // Offered as it is now once its check is through.
    await expect
      .poll(
        async () => {
          const listed = await page.request.get("/api/v1/templates");
          const { items } = (await listed.json()) as { items: Template[] };
          return items.find(({ name }) => name === "minimal")?.capabilities;
        },
        { timeout: scaled(120_000), intervals: [1_000] },
      )
      .toContain("desktop");
    await say(page, "And now?");
    // It stands already: no start to wait for.
    await expect(page.getByText("Still here.")).toBeVisible({
      timeout: scaled(60_000),
    });
    await done(page);
    await capture(page, "made-a-desktop-meanwhile");
  } finally {
    const now = (await all()).find(({ name }) => name === "minimal");
    if (now) await write(minimal, now.version);
  }
});
type Template = {
  name: string;
  image: string;
  capabilities: string[];
  version: number;
};
