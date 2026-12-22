import { writeFile } from "node:fs/promises";

import AxeBuilder from "@axe-core/playwright";
import { expect, test } from "@playwright/test";

import { capture } from "./evidence";
import { bootstrap } from "./ux/flow";

const PERSON = "person@example.invalid";

test.skip(
  !process.env.TQA_STACK_URL,
  "Requires the owned password-reset stack",
);

// TEST: WEB-E2E-163
// ADR-0043 on the real gateway: an administrator makes a reset link, the person sets a password with it in a fresh
// browser, their earlier browser is signed out, the new password signs in and the used link is refused. A suite of its
// own (deploy/tests/demo.py --suite password-reset): signing in, joining and each use of a link count against one limit
// of 10 a minute from an address (crates/tqa-gateway/src/auth/rate.rs). This test makes 6 and the accounts suite 5, so
// with the administrator's sign-in one stack for both could pass it.
test("WEB-E2E-163 a forgotten password is reset with a link on the real stack", async ({
  page,
  browser,
  baseURL,
}) => {
  test.setTimeout(180_000);
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const stamp = Date.now();
  const forgotten = `synthetic-forgotten-${stamp}`;
  const chosen = `synthetic-chosen-${stamp}`;
  await bootstrap(page);

  // The person, joined through the public API, is signed in on a browser of theirs.
  const invited = await page.request.post("/api/v1/invitations", {
    headers: { Origin: baseURL },
    data: { email: PERSON, role: "member" },
  });
  expect(invited.status()).toBe(201);
  const { token } = (await invited.json()) as { token: string };
  const earlier = await browser.newContext({ baseURL });
  const laptop = await earlier.newPage();
  const joined = await laptop.request.post("/api/v1/invitations/accept", {
    headers: { Origin: baseURL },
    data: { token, password: forgotten },
  });
  expect(joined.ok()).toBe(true);
  await laptop.goto("/settings/account");
  await expect(
    laptop.getByRole("region", { name: "Password", exact: true }),
  ).toBeVisible();
  const before = (await laptop.request.get("/api/v1/auth/me")).status();

  let path = "";
  await test.step("an administrator makes the link in Settings › People", async () => {
    await page.goto("/settings/people");
    const row = page.getByRole("row", { name: /person@example\.invalid/ });
    await row
      .getByRole("button", { name: `More actions for ${PERSON}` })
      .click();
    await page
      .getByRole("menuitem", { name: `Make a reset link for ${PERSON}` })
      .click();
    await page
      .getByRole("dialog", { name: `Make a reset link for ${PERSON}?` })
      .getByRole("button", { name: "Make link" })
      .click();
    const made = page.getByRole("dialog", { name: "Reset link made" });
    const link = new URL(
      await made.getByRole("textbox", { name: "Reset link" }).inputValue(),
    );
    expect(link.origin).toBe(new URL(baseURL).origin);
    expect(link.pathname).toMatch(/^\/reset\/[A-Za-z0-9_-]+$/);
    path = link.pathname;
    await made.getByRole("button", { name: "I’ve copied it" }).click();
    await expect(row).toContainText("Reset link waiting, expires");
    await capture(page, "stack-reset-waiting");
  });

  // Making the link changes nothing for the person yet.
  expect((await laptop.request.get("/api/v1/auth/me")).status()).toBe(200);

  const fresh = await browser.newContext({ baseURL });
  const phone = await fresh.newPage();
  let referrerPolicy: string | null = null;
  await test.step("a fresh browser opens it under the page policy", async () => {
    const opened = await phone.goto(path);
    expect(opened?.status()).toBe(200);
    const headers = opened?.headers() ?? {};
    referrerPolicy = headers["referrer-policy"] ?? null;
    expect(referrerPolicy).toBe("same-origin");
    const policy = headers["content-security-policy"] ?? "";
    expect(policy).toContain("default-src 'self'");
    expect(policy).toMatch(/script-src 'self' 'nonce-[^']+' 'strict-dynamic'/);
    expect(policy).toContain("connect-src 'self'");
    expect(policy).toContain("form-action 'self'");
    expect(policy).toContain("frame-ancestors 'none'");
    await expect(phone.getByRole("textbox", { name: "Email" })).toHaveValue(
      PERSON,
    );
    expect(
      (await new AxeBuilder({ page: phone }).analyze()).violations,
    ).toEqual([]);
    await capture(phone, "stack-reset-page");
  });

  await test.step("it sets a password, and signs nobody in", async () => {
    await phone.getByLabel("New password", { exact: true }).fill(chosen);
    await phone.getByLabel("Confirm password", { exact: true }).fill(chosen);
    await phone.getByRole("button", { name: "Set password" }).click();
    await expect(phone).toHaveURL(/\/login\?reset=done$/);
    await expect(phone.getByRole("status")).toHaveText(
      "Your password is changed. Sign in with the new one.",
    );
    expect((await phone.request.get("/api/v1/auth/me")).status()).toBe(401);
  });

  let after = 0;
  await test.step("the person's earlier browser is signed out", async () => {
    after = (await laptop.request.get("/api/v1/auth/me")).status();
    expect(after).toBe(401);
    await laptop.reload();
    await expect(laptop).toHaveURL(/\/login\?next=%2Fsettings%2Faccount$/);
    await expect(
      laptop.getByRole("button", { name: "Sign in", exact: true }),
    ).toBeVisible();
  });

  let oldPassword = 0;
  let newPassword = 0;
  await test.step("only the new password signs in", async () => {
    const refused = await laptop.request.post("/api/v1/auth/login", {
      headers: { Origin: baseURL },
      data: { email: PERSON, password: forgotten },
    });
    oldPassword = refused.status();
    expect(oldPassword).toBe(401);
    await phone.getByLabel("Email", { exact: true }).fill(PERSON);
    await phone.getByLabel("Password", { exact: true }).fill(chosen);
    const answer = phone.waitForResponse("**/api/v1/auth/login");
    await phone.getByRole("button", { name: "Sign in", exact: true }).click();
    newPassword = (await answer).status();
    expect(newPassword).toBe(200);
    await expect(
      phone.getByRole("heading", { name: "What should the agent do?" }),
    ).toBeVisible();
  });

  let usedLink: [number, string | null] = [0, null];
  await test.step("the used link is refused", async () => {
    const answer = laptop.waitForResponse("**/api/v1/password-resets/lookup");
    await laptop.goto(path);
    const response = await answer;
    const body = (await response.json()) as { error?: { code?: string } };
    usedLink = [response.status(), body.error?.code ?? null];
    expect(usedLink).toEqual([400, "reset_invalid"]);
    await expect(
      laptop.getByText(/^This reset link can’t be used\./),
    ).toBeVisible();
    await expect(
      laptop.getByLabel("New password", { exact: true }),
    ).toHaveCount(0);
    await capture(laptop, "stack-reset-used");
    await page.reload();
    const row = page.getByRole("row", { name: /person@example\.invalid/ });
    await expect(row).toBeVisible();
    await expect(row).not.toContainText("Reset link waiting");
  });
  await earlier.close();
  await fresh.close();

  if (process.env.TQA_STACK_RESULT)
    await writeFile(
      process.env.TQA_STACK_RESULT,
      JSON.stringify({
        earlierSession: [before, after],
        oldPassword,
        newPassword,
        usedLink,
        referrerPolicy,
      }),
      { mode: 0o600 },
    );
});
