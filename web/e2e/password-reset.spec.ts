import { signIn } from "./session";
import { expect, test } from "./test";

// TEST: WEB-E2E-166
// WEB-E2E-166 (ADR-0043, on the fake front): an administrator makes a reset link in Settings › People and sees it once;
// a second browser opens it, sets a password and lands on sign-in told the password changed; the used link then shows
// the one unusable state. The reset page is the app's own policy page: its CSP with a fresh nonce, never stored, and
// it sends no referrer, so the link in its address reaches no other server.
test("WEB-E2E-166 the reset page carries the app's policy, is never stored and sends no referrer", async ({
  page,
}) => {
  const response = await page.request.get("/reset/synthetic-reset-token");
  expect(response.status()).toBe(200);
  const headers = response.headers();
  const policy = headers["content-security-policy"] ?? "";
  expect(policy).toMatch(/script-src 'self' 'nonce-[^']+' 'strict-dynamic'/);
  expect(policy).toContain("connect-src 'self'");
  expect(policy).toContain("frame-ancestors 'none'");
  expect(headers["cache-control"] ?? "").toContain("no-store");
  const html = await response.text();
  expect(html).toMatch(/<meta name="referrer" content="no-referrer"\/?>/);
});

test("WEB-E2E-166 a forgotten password is reset with a link an administrator makes", async ({
  page,
  browser,
}) => {
  test.setTimeout(90_000);
  await signIn(page);
  await page.goto("/settings/people");
  const theirs = page.getByRole("row", { name: /colleague@example\.invalid/ });
  await theirs
    .getByRole("button", { name: "More actions for colleague@example.invalid" })
    .click();
  await page
    .getByRole("menuitem", {
      name: "Make a reset link for colleague@example.invalid",
    })
    .click();
  const confirm = page.getByRole("dialog", {
    name: "Make a reset link for colleague@example.invalid?",
  });
  await confirm.getByRole("button", { name: "Make link" }).click();
  const made = page.getByRole("dialog", { name: "Reset link made" });
  const link = await made
    .getByRole("textbox", { name: "Reset link" })
    .inputValue();
  expect(new URL(link).pathname).toMatch(/^\/reset\/.+/);
  await made.getByRole("button", { name: "I’ve copied it" }).click();
  await expect(made).toHaveCount(0);
  await expect(theirs).toContainText("Reset link waiting, expires");

  // A second browser, the person's: the link names their account and sets the password once.
  const visitor = await browser.newContext();
  const person = await visitor.newPage();
  const path = new URL(link).pathname;
  await person.goto(path);
  await expect(
    person.getByRole("heading", { name: "Choose a new password" }),
  ).toBeVisible();
  await expect(person).toHaveTitle("Reset password · TensorQuay Agent");
  await expect(person.getByRole("textbox", { name: "Email" })).toHaveValue(
    "colleague@example.invalid",
  );
  await person
    .getByLabel("New password", { exact: true })
    .fill("synthetic-reset-password");
  await person
    .getByLabel("Confirm password", { exact: true })
    .fill("synthetic-reset-password");
  await person.getByRole("button", { name: "Set password" }).click();
  await expect(person).toHaveURL(/\/login\?reset=done$/);
  await expect(person.getByRole("status")).toHaveText(
    "Your password is changed. Sign in with the new one.",
  );
  // Whose password it is comes along, never in the address (WEB-U-790).
  await expect(person.getByRole("textbox", { name: "Email" })).toHaveValue(
    "colleague@example.invalid",
  );
  await expect(person.getByLabel("Password", { exact: true })).toBeFocused();
  expect(person.url()).not.toContain("colleague");
  await expect(
    person.getByText(
      "Forgot your password? Ask your administrator for a reset link. If you are the only administrator, the admin guide says how to make one on the server (Get back in as the administrator).",
    ),
  ).toBeVisible();
  await person.goto(path);
  await expect(
    person.getByText(/^This reset link can’t be used\./),
  ).toBeVisible();
  await expect(person.getByLabel("New password", { exact: true })).toHaveCount(
    0,
  );
  await visitor.close();

  // Used, the link no longer waits on the person's row.
  await page.reload();
  await expect(theirs).not.toContainText("Reset link waiting");
});
