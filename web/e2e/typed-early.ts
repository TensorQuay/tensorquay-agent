import { expect, type Page } from "@playwright/test";

import { capture } from "./evidence";
import { signIn } from "./session";

// WEB-E2E-229: text typed while the page's scripts are still on their way stays once the page is live, and is sent.
// The scripts are held back as a slow line would; the server's HTML with its fields is there from the start.

const EMAIL = "early@example.invalid";
const PASSWORD = "synthetic-early-password";
const TOKEN = "synthetic-early-token";

/** Holds every script file of the page until the returned call. */
async function holdScripts(page: Page) {
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/_next/static/**/*.js*", async (route) => {
    await held;
    await route.continue();
  });
  return release;
}

/** Types into `path`'s form before the page is live, lets it go live, then presses the button. */
export async function typedEarly(
  page: Page,
  engine: "chromium" | "webkit",
  path: "/login" | "/setup",
) {
  expect(page.context().browser()?.browserType().name()).toBe(engine);
  const setup = path === "/setup";
  const release = await holdScripts(page);
  // The answer is never waited for: what the press sends is what this case is about.
  const sent: unknown[] = [];
  await page.route(
    setup ? "**/api/v1/auth/bootstrap" : "**/api/v1/auth/login",
    async (route) => {
      sent.push(route.request().postDataJSON());
      await route.abort();
    },
  );
  await page.goto(path, { waitUntil: "commit" });
  const email = page.getByLabel("Email", { exact: true });
  const password = page.getByLabel("Password", { exact: true });
  const token = page.getByLabel("Setup token");
  const button = page.getByRole("button", {
    name: setup ? "Create administrator" : "Sign in",
    exact: true,
  });
  await email.pressSequentially(EMAIL);
  await password.pressSequentially(PASSWORD);
  if (setup) await token.pressSequentially(TOKEN);
  await expect(button, "typed before the page is live").toBeDisabled();

  release();
  await expect(button).toBeEnabled();
  await expect(email).toHaveValue(EMAIL);
  await expect(password).toHaveValue(PASSWORD);
  if (setup) await expect(token).toHaveValue(TOKEN);
  await capture(page, `typed-early-${path.slice(1)}-${engine}`);

  await button.click();
  await expect
    .poll(() => sent)
    .toEqual([
      { email: EMAIL, password: PASSWORD, ...(setup ? { token: TOKEN } : {}) },
    ]);
}

/** Types a message into New task before the page is live: it stays, and Send sends it. */
export async function messageTypedEarly(
  page: Page,
  engine: "chromium" | "webkit",
) {
  expect(page.context().browser()?.browserType().name()).toBe(engine);
  const text = "Write the monthly report";
  await page.goto("/login");
  await signIn(page);
  const release = await holdScripts(page);
  await page.goto("/", { waitUntil: "commit" });
  const box = page.getByLabel("Message", { exact: true });
  const send = page.getByRole("button", { name: "Send", exact: true });
  await box.pressSequentially(text);
  await expect(send, "typed before the page is live").toBeDisabled();

  release();
  await expect(send).toBeEnabled();
  await expect(box).toHaveValue(text);
  await capture(page, `typed-early-new-task-${engine}`);

  await send.click();
  await expect(page).toHaveURL(/\/c\//);
  await expect(page.getByText(text, { exact: true }).first()).toBeVisible();
}

/** A kept message comes back in front of what was typed before the page was live; Send sends both. */
export async function keptAndTypedEarly(
  page: Page,
  engine: "chromium" | "webkit",
) {
  expect(page.context().browser()?.browserType().name()).toBe(engine);
  const kept = "Order 12 oak chairs.\nDeliver before Friday.";
  const both = `${kept}\n\nWri`;
  await page.goto("/login");
  await signIn(page);
  await page.goto("/");
  const box = page.getByLabel("Message", { exact: true });
  const send = page.getByRole("button", { name: "Send", exact: true });
  await box.fill(kept);
  await expect(send).toBeEnabled();
  // What keeps the text loads as the person begins to write; the page then goes with the message in it.
  await page.waitForLoadState("networkidle");
  const release = await holdScripts(page);
  await page.reload({ waitUntil: "commit" });
  await expect(box, "the box looks empty until the page is live").toHaveValue(
    "",
  );
  await box.pressSequentially("Wri");
  await expect(send, "typed before the page is live").toBeDisabled();

  release();
  await expect(box).toHaveValue(both);
  await capture(page, `typed-early-kept-${engine}`);

  const sent = page.waitForRequest(
    (request) =>
      request.method() === "POST" && request.url().endsWith("/messages"),
  );
  await send.click();
  expect((await sent).postDataJSON()).toMatchObject({ text: both });
}

/** Back fills a form as it was left, in some browsers whatever the page asks: never for the next person signed in. */
export async function nothingFromTheLastPerson(
  page: Page,
  engine: "chromium" | "webkit",
) {
  expect(page.context().browser()?.browserType().name()).toBe(engine);
  await page.goto("/login");
  await signIn(page);
  await page.goto("/");
  const box = page.getByLabel("Message", { exact: true });
  const send = page.getByRole("button", { name: "Send", exact: true });
  await box.fill("Offer Ana the job.");
  await expect(send).toBeEnabled();
  await page.waitForLoadState("networkidle");
  // The session runs out, and somebody else signs in on this computer.
  await page.goto("/login");
  await page.context().clearCookies();
  const response = await page.request.post("/api/v1/auth/login", {
    data: {
      email: "colleague@example.invalid",
      password: "synthetic-browser-password",
    },
  });
  expect(response.status()).toBe(200);

  await page.goBack();
  await expect(page).toHaveURL("/");
  await expect(box).toBeEnabled();
  await page.waitForLoadState("networkidle");
  await expect(box).toHaveValue("");
  await expect(send).toBeDisabled();
}
