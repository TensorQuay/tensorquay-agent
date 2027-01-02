import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { afterStart, budget } from "./stack-start";

// WEB-E2E-378: on the real stack, a command was refused a site while nobody had the task open. Whoever opens it later
// reads which site and why, once, under the turn it happened in; so after a reload and in a second tab. Allowed from
// Recently refused, the next command reaches it, and the old line stays and is still true. The driver
// (crates/tqa-sandbox/tests/egress/web_refused_stays.py) makes the refusal first and checks the stored results after.
test.skip(
  !process.env.TQA_REFUSED_TASK,
  "Requires the owned refused-site fixture",
);

const task = process.env.TQA_REFUSED_TASK ?? "";
const site = process.env.TQA_REFUSED_SITE ?? "";
const words = `The agent couldn't reach ${site}: it wasn't on the list of allowed sites. An administrator can allow it under Settings › Administration › Internet access.`;

async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await expect(page.locator(".skeleton")).toHaveCount(0);
  await mkdir(directory, { recursive: true });
  await page.screenshot({ path: join(directory, `refused-stays-${name}.png`) });
}

/** The sentence is there once, below its own question and above the next one, when there is one. */
async function told(page: Page, name: string, next?: string) {
  const main = page.getByRole("main");
  await expect(page.getByLabel("Run status")).toHaveText("Done");
  await expect(
    main.getByText("The command ended.", { exact: true }),
  ).toBeVisible();
  // The page as it is before the check, so that a red one has its picture too.
  await capture(page, name);
  const line = main.getByText(words, { exact: true });
  await expect(line, `${name}: the refused site is told once`).toHaveCount(1);
  await expect(line).toBeVisible();
  const at = async (text: string) =>
    (await main.getByText(text, { exact: true }).boundingBox())?.y ?? NaN;
  const y = (await line.boundingBox())?.y ?? NaN;
  expect(y, "under its own question").toBeGreaterThan(
    await at("Read the site."),
  );
  if (next) expect(y, "not in the next turn").toBeLessThan(await at(next));
}

/** The driver made the account; its stack is on this computer's own address (ux/flow.ts signs in over a network one). */
async function signIn(page: Page) {
  await page.goto("/login");
  await page
    .getByLabel("Email", { exact: true })
    .fill(process.env.TQA_REFUSED_EMAIL ?? "");
  await page
    .getByLabel("Password", { exact: true })
    .fill(process.env.TQA_STACK_PASSWORD ?? "");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByRole("textbox", { name: "Message" })).toBeVisible();
}

test("WEB-E2E-378 a site refused while no page was open is told to whoever opens the task later", async ({
  page,
}) => {
  // Its task has run already: nothing starts here.
  test.setTimeout(budget(0, 120_000));
  await page.setViewportSize({ width: 1440, height: 1000 });
  await signIn(page);
  await page.goto(`/c/${task}`);
  await told(page, "1-opened-later");
  await page.reload();
  await told(page, "2-reloaded");
  const second = await page.context().newPage();
  await second.setViewportSize({ width: 1440, height: 1000 });
  await second.goto(`/c/${task}`);
  await told(second, "3-second-tab");
  await second.close();

  // An administrator allows it, where the sentence says.
  await page.goto("/settings/internet-access");
  const row = page
    .getByRole("table", { name: "Recently refused" })
    .getByRole("row", { name: new RegExp(site.replaceAll(".", "\\.")) });
  await row.getByRole("button", { name: `Allow ${site}` }).click();
  const dialog = page.getByRole("dialog");
  await dialog.getByRole("button", { name: "Save rule" }).click();
  await expect(dialog).toBeHidden();
  await expect(row).toContainText("Allowed now");

  await page.goto(`/c/${task}`);
  const input = page.getByRole("textbox", { name: "Message" });
  await input.fill("Read it again.");
  await input.press("Enter");
  await expect(
    page
      .getByRole("main")
      .getByText("The command ended again.", { exact: true }),
  ).toBeVisible({ timeout: afterStart(30_000) });
  await told(page, "4-allowed-since", "Read it again.");
  await page.reload();
  await told(page, "5-allowed-reloaded", "Read it again.");
});
