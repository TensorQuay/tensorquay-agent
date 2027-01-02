import { randomUUID } from "node:crypto";

import { expect, test, type Page } from "@playwright/test";

import { pick } from "./choices";
import { axe, type } from "./settings-page";
import { signedIn } from "./ux/flow";

// WEB-E2E-060 on the real stack (WEB-E2E-039 and WEB-U-281/-287 back it up on the fake front): the Models check
// run by the real gateway against real addresses.
// - A route at localhost: inside the gateway's container localhost is the gateway itself, so nothing answers. This
//   stack's gateway has no host.docker.internal entry (deploy/compose/docker.yml), the plain-Linux case, so the
//   result says to use the computer's network address and offers no one-click change.
// - A server without the route's protocol endpoint: the stack's own web server (on the gateway's `web` network)
//   answers POST /v1/chat/completions with a 404 that names no model, so the check reports the missing endpoint.
// The usage setting (WEB-U-289) needs a model server refusing `stream_options`, which the stack's fake model can't do
// yet: it is checked live.

test.skip(!process.env.TQA_STACK_URL, "Requires the owned settings stack");
test.describe.configure({ mode: "serial" });

test.beforeAll(async ({ browser, baseURL }) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const page = await browser.newPage({ baseURL });
  try {
    await signedIn(page);
  } finally {
    await page.close();
  }
});

/** A route's own page (WEB-U-115): its form, from the title down to Save and Cancel. */
const routePage = (page: Page) => page.locator("form.settings-form-page");

/** Adds a keyless Chat Completions route at `address`, named `name` and shown as "Route <name>". */
async function addRoute(page: Page, name: string, address: string) {
  await page.goto("/settings/models");
  await page.getByRole("link", { name: "Add route" }).click();
  const form = routePage(page);
  await expect(
    form.getByRole("heading", { level: 2, name: "Add a route" }),
  ).toBeVisible();
  await form.locator("summary", { hasText: "Advanced" }).click();
  await type(page, "Route name", name, form);
  await type(page, "Display name", `Route ${name}`, form);
  await type(page, "Address", address, form);
  await type(page, "Model", "qwen3:4b", form);
  await pick(page, "Send the key", "No key", form);
  await form.getByRole("button", { name: "Save" }).click();
  await expect(page.getByText(`Saved route Route ${name}.`)).toBeVisible();
}

/** Runs a route's check from its menu; returns the dialog and its result once the real gateway has answered. */
async function runCheck(page: Page, label: string) {
  await page
    .getByRole("button", { name: `More actions for route ${label}` })
    .click();
  await page.getByRole("menuitem", { name: `Check route ${label}` }).click();
  const dialog = page.getByRole("dialog", { name: `Check route ${label}` });
  await dialog.getByRole("button", { name: "Run check" }).click();
  const result = dialog.getByRole("region", { name: "Check result" });
  // The real probe waits on the network: at most its connect and request timeouts.
  await expect(result).toBeVisible({ timeout: 60_000 });
  return { dialog, result };
}

/**
 * Removes a route this spec added, so the suite's other specs see only their own. A delete names the version it read
 * (without one the gateway answers 409, admin.rs version_query). Returns the status, 404 when it was never added, or 0
 * when the call couldn't be made: cleanup never throws over the test's own failure.
 */
async function removeRoute(page: Page, name: string): Promise<number> {
  try {
    const origin = new URL(page.url()).origin;
    const listed = await page.request.get("/api/v1/admin/routes");
    if (!listed.ok()) return listed.status();
    const { items } = (await listed.json()) as {
      items: { name: string; version: number }[];
    };
    const route = items.find((item) => item.name === name);
    if (!route) return 404;
    const removed = await page.request.delete(
      `/api/v1/admin/routes/${name}?version=${route.version}`,
      { headers: { "Idempotency-Key": randomUUID(), Origin: origin } },
    );
    return removed.status();
  } catch {
    return 0;
  }
}

test("WEB-E2E-060 the Models check against real addresses: localhost, and a server without the endpoint", async ({
  page,
}) => {
  test.setTimeout(180_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await signedIn(page);
  const removed: number[] = [];
  try {
    // A route at localhost: unreachable from the gateway's container, and here no host.docker.internal to offer.
    await addRoute(page, "stack-localhost", "http://localhost:11434/v1");
    const local = await runCheck(page, "Route stack-localhost");
    await expect(local.result).toContainText(
      "The check failed. The server could not be reached.",
    );
    await expect(
      local.result.getByText(
        "Here localhost is the gateway's own container, not this computer, and host.docker.internal doesn't resolve on this installation. Use this computer's network address instead, with the same port.",
      ),
    ).toBeVisible();
    await expect(
      local.result.getByRole("button", { name: "Use host.docker.internal" }),
    ).toHaveCount(0);
    await axe(page);
    await local.dialog.getByRole("button", { name: "Done" }).click();

    // A real server that has no Chat Completions endpoint: the stack's web server.
    await addRoute(page, "stack-noendpoint", "http://web:3000/v1");
    const missing = await runCheck(page, "Route stack-noendpoint");
    await expect(missing.result).toContainText(
      "The check failed. The server has no endpoint for this route's protocol at this address.",
    );
    await expect(
      missing.result.getByText(
        "This route speaks Chat Completions. Check the address (it often ends in /v1), or edit the route and try Responses or Messages under Advanced › Connection.",
      ),
    ).toBeVisible();
    await axe(page);
    await missing.dialog.getByRole("button", { name: "Done" }).click();
  } finally {
    removed.push(await removeRoute(page, "stack-localhost"));
    removed.push(await removeRoute(page, "stack-noendpoint"));
  }
  // Checked after, so a failed cleanup never hides a failure in the checks above.
  expect(removed, "both routes this spec added, removed").toEqual([204, 204]);
});

// WEB-E2E-154 on the real stack (WEB-U-558..560 back it up on the fake front): the GA check of the published 18.3.2
// (2 Dec 2026) found a newcomer's route at localhost failing with nothing said on New task, its reason three clicks
// deep, and "use the network address" a second dead end for a server listening on 127.0.0.1 only. Here, against the
// real gateway: the check asks whether the server listens there; New task names the failing route with Check it,
// which opens that route's check on Models and runs it; and the failed pill on the list does the same.
test("WEB-E2E-154 a failing local route: the check's listening question, New task's notice and Check it", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await signedIn(page);
  const name = "stack-local-154";
  const label = `Route ${name}`;
  const LISTEN =
    "Is the server running, and listening on that address? Ollama listens on 127.0.0.1 only unless it is started with OLLAMA_HOST=0.0.0.0:11434.";
  // The gateway checks a route at most once every 30 seconds (Checked too recently, settings-models.md): each check
  // after the first waits that long from the one before, so it runs rather than being refused.
  let checkedAt = 0;
  const checkable = () =>
    page.waitForTimeout(Math.max(0, checkedAt + 31_000 - Date.now()));
  let removed = 0;
  try {
    await addRoute(page, name, "http://localhost:11434/v1");
    const first = await runCheck(page, label);
    checkedAt = Date.now();
    await expect(first.result.getByText(LISTEN)).toBeVisible();
    // WEB-U-562 on the real gateway: within its 30 s, Run again shows that check with its time, not "Checked too
    // recently"; and so does the route's check opened again from the list, from the result the gateway stored (G7:
    // right after install, the installer's own check was the one refused).
    const SHOWN_LAST =
      /^This is the last check, run at .+\. A new one can run in \d+ s\.$/;
    await first.dialog.getByRole("button", { name: "Run again" }).click();
    await expect(first.dialog.getByText(SHOWN_LAST)).toBeVisible();
    await expect(first.result.getByText(LISTEN)).toBeVisible();
    await expect(first.dialog).not.toContainText("Checked too recently");
    await first.dialog.getByRole("button", { name: "Done" }).click();
    const reopened = await runCheck(page, label);
    await expect(reopened.dialog.getByText(SHOWN_LAST)).toBeVisible();
    await expect(reopened.result.getByText(LISTEN)).toBeVisible();
    await reopened.dialog.getByRole("button", { name: "Done" }).click();

    // New task, on that route: said before a task is sent, with Check it for the administrator.
    await page.goto("/");
    await pick(page, "Model", label);
    const notice = page.locator(".start-notice", {
      hasText: `The model ${label} didn't pass its last check: a task with it may fail.`,
    });
    await expect(notice).toBeVisible();
    await axe(page);
    await checkable();
    await notice.getByRole("link", { name: "Check it" }).click();

    // Models opens that route's check and runs it at once; the address is the list's own again.
    const opened = page.getByRole("dialog", { name: `Check route ${label}` });
    await expect(opened).toBeVisible();
    const again = opened.getByRole("region", { name: "Check result" });
    await expect(again).toBeVisible({ timeout: 60_000 });
    checkedAt = Date.now();
    await expect(again.getByText(LISTEN)).toBeVisible();
    await expect(page).toHaveURL(/\/settings\/models$/);
    await opened.getByRole("button", { name: "Done" }).click();

    // The failed pill on the list opens the same check, and runs it.
    await checkable();
    await page
      .getByRole("button", { name: `Check failed: check ${label} again` })
      .click();
    const fromPill = page.getByRole("dialog", { name: `Check route ${label}` });
    await expect(
      fromPill.getByRole("region", { name: "Check result" }),
    ).toBeVisible({ timeout: 60_000 });
    await axe(page);
    await fromPill.getByRole("button", { name: "Done" }).click();
  } finally {
    removed = await removeRoute(page, name);
  }
  expect(removed, "the route this spec added, removed").toBe(204);
});

// TEST: WEB-E2E-398
// A route's address without /v1 on the real stack (WEB-E2E-397 backs it up on the fake front; found on 31 Dec 2026 with an address
// as other tools take it): the stack's own model server has its endpoints under /v1 only. The real gateway looks there once, with
// the route's key; one click fills in the address, and the check then passes. The route ends as it began.
test("WEB-E2E-398 an address without /v1 against a real server: the offered address works", async ({
  page,
}) => {
  test.setTimeout(240_000);
  await page.setViewportSize({ width: 1440, height: 1000 });
  await signedIn(page);
  const whole = "http://fake-model:8080/v1";
  const form = routePage(page);
  const address = form.getByLabel("Address", { exact: true });
  const edit = async () => {
    await page.goto("/settings/models");
    await page.getByRole("link", { name: "Edit route Fixture" }).click();
    const change = form.getByRole("button", { name: "Change the address" });
    await change.or(address).first().waitFor();
    if (await change.isVisible()) await change.click();
    await expect(address).toBeVisible();
  };
  const save = async () => {
    await form.getByRole("button", { name: "Save" }).click();
    await expect(page.getByText("Saved route Fixture.")).toBeVisible();
  };
  await edit();
  await expect(address).toHaveValue(whole);
  try {
    await address.fill("http://fake-model:8080");
    await save();
    const { result } = await runCheck(page, "Fixture");
    await expect(result).toContainText(
      "The check failed. The server has no endpoint for this route's protocol at this address.",
    );
    await expect(
      result.getByText(
        `The server has an endpoint for Chat Completions at ${whole}.`,
      ),
    ).toBeVisible();
    await axe(page);
    await result.getByRole("button", { name: `Use ${whole}` }).click();
    await expect(address).toHaveValue(whole);
    await expect(address).toBeFocused();
    await save();
    const again = await runCheck(page, "Fixture");
    await expect(again.result).toContainText(
      "Verified: this route works for tasks.",
    );
    await again.dialog.getByRole("button", { name: "Done" }).click();
  } finally {
    // The suite's other specs need the route: after a failure above it may still lack /v1.
    await edit();
    if ((await address.inputValue()) !== whole) {
      await address.fill(whole);
      await save();
    }
  }
});
