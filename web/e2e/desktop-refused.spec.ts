import { randomUUID } from "node:crypto";

import { chooseEnvironment } from "./environment";
import { signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// A Desktop runs only in Docker (ADR-0006, GW-U-242): an installation of microVMs alone refuses the task, and a task
// whose files are in a microVM can't switch. The gateway's answer is the one of crates/tqa-gateway/tests/
// workspace_backend.rs; the picker offers Desktop all the same.
const REFUSED = {
  status: 409,
  json: {
    error: {
      code: "desktop_needs_docker",
      message: "desktop_needs_docker",
      retryable: false,
    },
  },
};

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["desktop"]);
});

/** The person learns that it is the Desktop, and that another environment helps; never to do the same again. */
async function saysWhatHelps(page: Page) {
  const said = page.getByRole("alert").filter({ hasText: /\S/ }).first();
  await expect(said).toBeVisible();
  await expect(said).toContainText("Desktop");
  await expect(said).toContainText(/another environment/i);
  await expect(said).not.toContainText(/doesn't recognise|try again|retry/i);
}

test("WEB-E2E-302 New task with Desktop where only microVMs run says why, and keeps the text", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/");
  await chooseEnvironment(page, "Desktop");
  await page.route("**/api/v1/conversations", async (route) => {
    if (route.request().method() === "POST") await route.fulfill(REFUSED);
    else await route.fallback();
  });
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.fill("Fill in the form.");
  await input.press("Enter");
  await saysWhatHelps(page);
  // Not what was just refused: no Desktop runs here, in this new task or in the next (18.6.6).
  await expect(
    page.getByRole("alert").filter({ hasText: /\S/ }).first(),
  ).not.toContainText(/in a new task/i);
  await expect(input).toHaveValue("Fill in the form.");
});

test("WEB-E2E-302 a task whose files are in a microVM says why it can't switch to Desktop, and stays as it was", async ({
  page,
}) => {
  await signIn(page);
  const made = await page.request.post("/api/v1/conversations", {
    headers: { "Idempotency-Key": randomUUID() },
    data: { title: "In a microVM", model_route: "local", template: "minimal" },
  });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  await page.goto(`/c/${id}`);
  await page.route(`**/api/v1/conversations/${id}/environment`, (route) =>
    route.fulfill(REFUSED),
  );
  await chooseEnvironment(page, "Desktop");
  await page
    .getByRole("group", { name: "Switch environment" })
    .getByRole("button", { name: "Switch to Desktop" })
    .click();
  await saysWhatHelps(page);
  await expect(
    page.getByRole("button", { name: "Environment: Minimal" }),
  ).toBeVisible();
});
