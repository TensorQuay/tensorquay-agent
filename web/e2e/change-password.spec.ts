import { signIn } from "./session";
import { expect, test } from "./test";

// TEST: WEB-E2E-168
// WEB-E2E-168 (design password-reset §8, on the fake front): a person changes their own password in the account page's
// Password section; a wrong current password is said under its field, a change says once that every other session
// ended and empties the fields, the page stays signed in, and sign-in then takes only the new password.
test("WEB-E2E-168 a person changes their own password on the account page", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/settings/account");
  const section = page.getByRole("region", { name: "Password" });
  const current = section.getByLabel("Current password", { exact: true });
  const next = section.getByLabel("New password", { exact: true });
  const confirm = section.getByLabel("Confirm new password", { exact: true });
  await current.fill("wrong");
  await next.fill("synthetic-changed-password");
  await confirm.fill("synthetic-changed-password");
  await section.getByRole("button", { name: "Change password" }).click();
  await expect(current).toHaveAccessibleDescription(
    /That isn’t your current password\./,
  );
  await expect(current).toBeFocused();

  await current.fill("synthetic-browser-password");
  await section.getByRole("button", { name: "Change password" }).click();
  await expect(
    section.getByText(
      "Your password was changed. You’re signed out everywhere else.",
    ),
  ).toHaveAttribute("role", "status");
  await expect(current).toHaveValue("");
  await expect(next).toHaveValue("");
  await expect(confirm).toHaveValue("");
  // This session stays signed in.
  await page.reload();
  await expect(section).toBeVisible();

  const login = (password: string) =>
    page.request.post("/api/v1/auth/login", {
      data: { email: "member@example.invalid", password },
    });
  expect((await login("synthetic-browser-password")).status()).toBe(401);
  expect((await login("synthetic-changed-password")).status()).toBe(200);
});
