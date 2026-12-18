import type { Page, Route } from "@playwright/test";

import { signIn } from "./session";
import { expect, resetFront, test } from "./test";

// WEB-E2E-185: somebody fills in a settings form and goes to another window for a key or an address. If the server
// couldn't be reached as they came back, as while the gateway restarts behind a proxy, the whole form gave way to
// "could not be loaded", with everything typed lost (found on 16 Dec 2026).
const FORMS: readonly (readonly [path: string, opened?: string])[] = [
  ["/settings/agent-profiles/new"],
  ["/settings/models/new"],
  ["/settings/models/local"],
  ["/settings/environments/new"],
  ["/settings/environments/workstation"],
  ["/settings/keys/shared/new"],
  ["/settings/keys/shared", "GITHUB_TEAM"],
  ["/settings/limits", "Edit Sleep after idle"],
  ["/settings/internet-access", "Add a site"],
  ["/settings/connectors", "Add connector"],
  ["/settings/decision-engines", "Add decision engine"],
  ["/settings/keys/shared", "Add a shared key"],
];

const bad = (route: Route) =>
  route.fulfill({ status: 502, body: "Bad Gateway" });

/** The reader comes back to the window after more than a minute, so the page reads again what it shows. */
async function comeBack(page: Page) {
  await page.clock.setSystemTime(Date.now() + 70_000);
  const refused = page.waitForResponse((response) => response.status() === 502);
  await page.evaluate(() =>
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true })),
  );
  await refused;
  await page.waitForTimeout(1_500);
}

for (const [path, opened] of FORMS)
  test(`WEB-E2E-185 ${path}${opened ? ` (${opened})` : ""}: what was typed stays while the server can't be reached`, async ({
    page,
    request,
  }) => {
    await resetFront(request, ["shared-host-keys"]);
    await signIn(page);
    await page.goto(path);
    // A shared key's own page, by its link in the list: its address holds an id.
    const key = opened === "GITHUB_TEAM";
    if (key) {
      await page.getByRole("link", { name: opened, exact: true }).click();
      await page.waitForURL(/\/settings\/keys\/shared\/.+/);
      await expect(page.getByLabel("Web address")).toBeVisible();
    } else if (opened)
      await page.getByRole("button", { name: opened, exact: true }).click();
    // A decision engine's kind comes first, then its fields.
    const kind = page.getByRole("radio", { name: "Your own engine" });
    if (path === "/settings/decision-engines") {
      await kind.check();
      await page.getByRole("button", { name: "Continue" }).click();
    }
    const form =
      opened && !key ? page.getByRole("dialog") : page.getByRole("main");
    const field = form
      .locator(
        "input:not([type=checkbox]):not([type=radio]):not([type=search]):not([readonly]):not([disabled]):visible, textarea:visible",
      )
      .first();
    const typed =
      (await field.getAttribute("type")) === "number" ? "7" : "half-typed";
    await field.fill(typed);
    const mine = await field.elementHandle();
    await page.route("**/api/**", bad);
    await comeBack(page);
    expect(await mine?.evaluate((element) => element.isConnected)).toBe(true);
    await expect(field).toHaveValue(typed);
  });

// Nothing is open here to lose: a list that couldn't be read says so, rather than showing an old one as today's.
test("WEB-E2E-185 a settings list with nothing open says that it could not be read, and Try again reads it", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/settings/connectors");
  const add = page.getByRole("button", { name: "Add connector" });
  await expect(add).toBeVisible();
  await page.route("**/api/**", bad);
  await comeBack(page);
  await expect(add).toHaveCount(0);
  await page.unroute("**/api/**", bad);
  await page.getByRole("button", { name: "Try again" }).last().click();
  await expect(add).toBeVisible();
});
