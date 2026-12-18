import { randomUUID } from "node:crypto";

import { HOLD } from "./front/stream.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

/** Holds every message POST until the returned release is called, so the composer stays in its sending state. */
async function holdSends(page: Page) {
  let release = () => {};
  const held = new Promise<void>((resolve) => {
    release = resolve;
  });
  await page.route("**/api/v1/conversations/*/messages", async (route) => {
    if (route.request().method() === "POST") await held;
    await route.continue();
  });
  return () => release();
}

/** A task whose agent works (a held fake run), and its message box. */
async function working(page: Page) {
  await signIn(page);
  await page.goto(await createConversation(page));
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.fill(HOLD);
  await input.press("Enter");
  await expect(page.getByLabel("Run status")).toHaveText(/^Working…/);
  await expect(page.getByText("I’ll check the project files.")).toBeVisible();
  return input;
}

const resume = async (page: Page) => {
  const task = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  await page.request.post(`/api/v1/conversations/${task}/fixture-resume`);
};

// WEB-E2E-165: the composer keeps the keyboard's focus when the person sends while the agent works, so they can go
// on typing (the owner's rule: keep the focus unless the person moves away). While the message is sent the box
// looks unavailable, as a disabled one does, and takes no text; then it takes text again.
test("WEB-E2E-165 the composer keeps its focus when a message is sent with Enter while the agent works", async ({
  page,
}) => {
  const input = await working(page);
  const release = await holdSends(page);
  const disabledOpacity = await input.evaluate((element) => {
    const probe = element.cloneNode() as HTMLTextAreaElement;
    probe.disabled = true;
    element.after(probe);
    const opacity = getComputedStyle(probe).opacity;
    probe.remove();
    return opacity;
  });

  await input.focus();
  await page.keyboard.type("Also list the tests.");
  await page.keyboard.press("Enter");
  await expect(input).toHaveValue("");
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("aria-disabled", "true");
  expect(
    await input.evaluate((element) => getComputedStyle(element).opacity),
  ).toBe(disabledOpacity);
  expect(
    await input.evaluate((element) => getComputedStyle(element).cursor),
  ).toBe("not-allowed");

  release();
  await expect(
    page.getByRole("list", { name: "Messages waiting for the agent" }),
  ).toHaveText(/Also list the tests\./);
  await expect(input).not.toHaveAttribute("aria-disabled");
  await expect(input).toBeFocused();
  await page.keyboard.type("And the README.");
  await expect(input).toHaveValue("And the README.");
  await resume(page);
});

test("WEB-E2E-165 the composer keeps its focus when a message is sent with Send after this", async ({
  page,
}) => {
  const input = await working(page);
  await input.fill("Also list the tests.");
  await page.getByRole("button", { name: "Send after this" }).click();
  await expect(
    page.getByRole("list", { name: "Messages waiting for the agent" }),
  ).toHaveText(/Also list the tests\./);
  await expect(input).not.toHaveAttribute("aria-disabled");
  await expect(input).toBeFocused();
  await page.keyboard.type("And the README.");
  await expect(input).toHaveValue("And the README.");
  await resume(page);
});

// WEB-E2E-165, a queued task (decided on 15 Dec 2026): every waiting state keeps a focused box focused. Sent with
// Enter, the message waits for a free slot: the box keeps the focus, says why it takes no text (its description, the
// composer's reason) and takes nothing; Enter sends nothing more. Then the task runs, and the box takes text again.
test("WEB-E2E-165 the composer keeps its focus while the task waits for a free slot", async ({
  page,
}) => {
  await signIn(page);
  const path = await createConversation(page);
  const id = path.slice("/c/".length);
  await page.goto(path);
  const bar = page.getByRole("region", { name: "Task header" });
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  let posts = 0;
  page.on("request", (request) => {
    if (
      request.method() === "POST" &&
      request.url().endsWith(`/conversations/${id}/messages`)
    )
      posts += 1;
  });
  await input.focus();
  await page.keyboard.type("Wait for a free slot");
  await page.keyboard.press("Enter");
  await expect(bar.getByRole("status")).toHaveText(/^Waiting for a free slot/);
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("aria-disabled", "true");
  await expect(input).toHaveAttribute("readonly", "");
  await expect(input).toHaveJSProperty("disabled", false);
  await expect(input).toHaveAccessibleDescription(
    "You can reply once it starts.",
  );
  await page.keyboard.type("More");
  await page.keyboard.press("Enter");
  await expect(input).toHaveValue("");
  expect(posts).toBe(1);

  for (let stage = 0; stage < 4; stage += 1) {
    const response = await page.request.post(
      `/api/v1/conversations/${id}/_fixture/admission`,
    );
    expect(response.status()).toBe(200);
  }
  await expect(bar.getByRole("status")).toHaveText("Done");
  await expect(input).not.toHaveAttribute("aria-disabled");
  await expect(input).toBeFocused();
  await page.keyboard.type("And the README.");
  await expect(input).toHaveValue("And the README.");
});

// WEB-E2E-165, a task's first message from New task while every slot is busy (decided on 15 Dec 2026): the app moves
// to the task page, and the box there has the focus New task's box had, read-only and aria-disabled while the task
// waits; then it takes text. A reload doesn't pull the focus again.
test("WEB-E2E-165 a first message sent from New task keeps the focus while it waits for a free slot", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/");
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.focus();
  await page.keyboard.type("Wait for a free slot");
  await page.keyboard.press("Enter");
  await page.waitForURL(/\/c\/[^/]+$/);
  const id = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  const bar = page.getByRole("region", { name: "Task header" });
  await expect(bar.getByRole("status")).toHaveText(/^Waiting for a free slot/);
  await expect(input).toBeFocused();
  await expect(input).toHaveAttribute("aria-disabled", "true");
  await expect(input).toHaveJSProperty("disabled", false);
  await expect(input).toHaveAccessibleDescription(
    "You can reply once it starts.",
  );
  // The arrival is used up: moving away leaves the box natively disabled, as any box that waits unfocused.
  await page.keyboard.press("Shift+Tab");
  await expect(input).not.toBeFocused();
  await expect(input).toHaveJSProperty("disabled", true);

  await page.reload();
  await expect(bar.getByRole("status")).toHaveText(/^Waiting for a free slot/);
  await expect(input).not.toBeFocused();
  await expect(input).toHaveJSProperty("disabled", true);

  for (let stage = 0; stage < 4; stage += 1) {
    const response = await page.request.post(
      `/api/v1/conversations/${id}/_fixture/admission`,
    );
    expect(response.status()).toBe(200);
  }
  await expect(bar.getByRole("status")).toHaveText("Done");
  await expect(input).toBeEnabled();
});

// WEB-U-273, "+" (15 Dec 2026): a focused "+" keeps the focus when the task begins to wait, and looks as a disabled
// button does (faded, a not-allowed pointer) while it opens nothing; once the task is done it is "+" again.
test("WEB-E2E-165 a focused + keeps the focus and the disabled look while the task waits", async ({
  page,
  baseURL,
}) => {
  await signIn(page);
  const path = await createConversation(page);
  const id = path.slice("/c/".length);
  await page.goto(path);
  const bar = page.getByRole("region", { name: "Task header" });
  const plus = page.getByRole("button", { name: "Attach files" });
  await plus.focus();
  await expect(plus).toBeFocused();
  const sent = await page.request.post(`/api/v1/conversations/${id}/messages`, {
    headers: { "Idempotency-Key": randomUUID(), Origin: baseURL ?? "" },
    data: { text: "Wait for a free slot", attachments: [] },
  });
  expect(sent.ok()).toBe(true);
  await expect(bar.getByRole("status")).toHaveText(/^Waiting for a free slot/);
  await expect(plus).toBeFocused();
  await expect(plus).toHaveAttribute("aria-disabled", "true");
  await expect(plus).toHaveJSProperty("disabled", false);
  await expect(plus).toHaveCSS("opacity", "0.4");
  await expect(plus).toHaveCSS("cursor", "not-allowed");
  for (let stage = 0; stage < 4; stage += 1) {
    const response = await page.request.post(
      `/api/v1/conversations/${id}/_fixture/admission`,
    );
    expect(response.status()).toBe(200);
  }
  await expect(bar.getByRole("status")).toHaveText("Done");
  await expect(plus).toBeFocused();
  await expect(plus).not.toHaveAttribute("aria-disabled");
  await expect(plus).toHaveCSS("opacity", "1");
});
