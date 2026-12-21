import type { Route } from "@playwright/test";

import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

/** The gateway's answer while its database is gone (the database-stops design, D5). */
const gone = (reason: string) => (route: Route) =>
  route.fulfill({
    status: 503,
    headers: { "retry-after": "1" },
    contentType: "application/json",
    body: JSON.stringify({
      error: {
        code: "store_unavailable",
        message: "event or account store is unavailable",
        retryable: true,
        reason,
      },
    }),
  });

// WEB-E2E-205 (the database-stops design, D6; found in review on 21 Dec 2026): while the database was gone, the app's
// first page said "Something went wrong. Please try again. Try again in 1 s." It says the server can't reach its
// database, with no countdown, and Try again opens the page once the database is back.
test("WEB-E2E-205 the app's first page says the database can't be reached, and opens on Try again", async ({
  page,
}) => {
  await signIn(page);
  const unreachable = gone("unreachable");
  await page.route("**/api/v1/**", unreachable);
  await page.goto("/");
  const alert = page.getByRole("main").getByRole("alert");
  await expect(alert).toHaveText(
    "The server can't reach its database. An administrator can check that it is running; the install guide's part “When the database stops” says how.",
  );
  await expect(page.getByText(/Something went wrong|Try again in/)).toHaveCount(
    0,
  );
  await page.unroute("**/api/v1/**", unreachable);
  await page
    .getByRole("main")
    .getByRole("button", { name: "Try again" })
    .click();
  await expect(
    page.getByRole("textbox", { name: "Message", exact: true }),
  ).toBeVisible();
  await expect(alert).toHaveCount(0);
});

// WEB-E2E-206 (D6): a task opened while the database's disk is full said "Loading task" or the generic words, and
// stayed so after space was freed. It says why, and opens by itself once the database answers.
test("WEB-E2E-206 a task whose database's disk is full says why and opens by itself", async ({
  page,
}) => {
  await signIn(page);
  const path = await createConversation(page);
  const full = gone("disk_full");
  await page.route("**/api/v1/**", full);
  await page.goto(path);
  const failure = page
    .getByRole("region", { name: "Task", exact: true })
    .getByRole("alert");
  await expect(failure).toHaveText(
    "The server's database has no disk space left. An administrator can free space; the database then starts again by itself within a minute or two.",
  );
  await expect(page.getByText("Loading task")).toHaveCount(0);
  await expect(page.getByText(/Try again in/)).toHaveCount(0);
  await page.unroute("**/api/v1/**", full);
  // No press: the page reads the task again by itself.
  await expect(
    page.getByRole("textbox", { name: "Message", exact: true }),
  ).toBeEnabled({ timeout: 20_000 });
  await expect(failure).toHaveCount(0);
});
