import type { Page } from "@playwright/test";

import { busyServer } from "./busy-server";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const TEXT = "Order 12 oak chairs";
const box = (page: Page) =>
  page.getByRole("textbox", { name: "Message", exact: true });
/** The ways to leave a task's page. */
const ways: Record<string, (page: Page, other: string) => Promise<unknown>> = {
  "New task": (page) =>
    page.getByRole("link", { name: "New task" }).first().click(),
  "another task": (page, other) =>
    page.locator(`a[href="${other}"]`).first().click(),
  "a reload": (page) => page.reload(),
  "a closed tab": (page) => page.close(),
};

// What a person asked for goes on when they leave its page (WEB-U-625). The server takes a second and, as the gateway
// does, drops what its sender has left.
test.describe("WEB-E2E-186 what was asked for goes on when its person leaves", () => {
  for (const [way, leave] of Object.entries(ways))
    test(`a message, Stop and Stop and send now, left by ${way}`, async ({
      page,
      context,
    }) => {
      test.setTimeout(90_000);
      await signIn(page);
      const other = await createConversation(page);
      const server = await busyServer();
      try {
        for (const press of ["message", "Stop", "Stop and send now"]) {
          const url = await createConversation(page);
          const tab = await context.newPage();
          await tab.goto(server.origin + url);
          await expect(box(tab)).toBeEnabled();
          if (press !== "message") {
            await box(tab).fill("Hold activity");
            await box(tab).press("Enter");
            await expect(
              tab.getByRole("button", { name: "Stop", exact: true }),
            ).toBeVisible();
            await expect(tab.getByText("Working…").first()).toBeVisible();
          }
          if (press === "Stop and send now") {
            await box(tab).fill(TEXT);
            await box(tab).press("Enter");
          }
          const button = tab.getByRole("button", { name: press, exact: true });
          if (press !== "message") await expect(button).toBeVisible();
          server.busy(/^POST (messages|cancel|send-now)$/);
          const asked = tab.waitForRequest((one) => one.method() === "POST");
          if (press === "message") {
            await box(tab).fill(TEXT);
            await box(tab).press("Enter");
          } else await button.click();
          await asked;
          await leave(tab, other);
          const name = { message: "messages", Stop: "cancel" }[press];
          await expect
            .poll(() => server.heard)
            .toEqual([`POST ${name ?? "send-now"}`]);
          server.busy(null);
          if (!tab.isClosed()) await tab.close();
          // Back in the task: the text is there once, and not in the box as well.
          await page.goto(url);
          if (press === "message")
            await expect(page.getByRole("article").getByText(TEXT)).toHaveCount(
              1,
            );
          if (press === "Stop")
            await expect(page.getByLabel("Run status")).toHaveText(/Stopped/);
          await expect(box(page)).toHaveValue("");
          server.heard.length = 0;
        }
      } finally {
        server.close();
      }
    });

  for (const [step, match, name] of [
    ["its task is made", /^POST conversations$/, "POST conversations"],
    ["its file goes up", /^POST uploads$/, "POST uploads"],
    ["its message goes out", /^POST messages$/, "POST messages"],
  ] as const)
    test(`New task, left while ${step}`, async ({ page }) => {
      await signIn(page);
      const server = await busyServer();
      try {
        await page.goto(`${server.origin}/`);
        await expect(box(page)).toBeEnabled();
        await box(page).fill(TEXT);
        await page
          .locator('input[type="file"]')
          .first()
          .setInputFiles({
            name: "chairs.txt",
            mimeType: "text/plain",
            buffer: Buffer.from("oak"),
          });
        server.busy(match);
        const asked = page.waitForRequest(
          (one) =>
            one.method() === "POST" &&
            match.test(
              `POST ${new URL(one.url()).pathname.split("/").pop() ?? ""}`,
            ),
        );
        await box(page).press("Enter");
        await asked;
        await page.getByRole("link", { name: "Channels" }).first().click();
        await expect(page).toHaveURL(/\/channels$/);
        await expect.poll(() => server.heard).toEqual([name]);
        // The list shows the task, its reader stays where they are, and the task has its message.
        const task = page.getByRole("link", { name: TEXT }).first();
        await expect(task).toBeVisible();
        await expect(page).toHaveURL(/\/channels$/);
        await task.click();
        await expect(page.getByRole("article").getByText(TEXT)).toHaveCount(1);
        await expect(box(page)).toHaveValue("");
      } finally {
        server.close();
      }
    });

  test("a Stop that fails after its person left is said where they are, with the way back", async ({
    page,
  }) => {
    await signIn(page);
    const url = await createConversation(page);
    const server = await busyServer();
    try {
      await page.goto(server.origin + url);
      await box(page).fill("Hold activity");
      await box(page).press("Enter");
      const stop = page.getByRole("button", { name: "Stop", exact: true });
      await expect(stop).toBeVisible();
      server.busy(/^POST cancel$/, 500);
      const asked = page.waitForRequest((one) => one.url().includes("/cancel"));
      await stop.click();
      await asked;
      await page.getByRole("link", { name: "Channels" }).first().click();
      const notice = page.getByRole("region", { name: "Notifications" });
      await expect(notice).toContainText("Stop");
      server.busy(null);
      await notice.getByRole("link", { name: "Open task" }).click();
      await expect(page).toHaveURL(new RegExp(`${url}$`));
      await expect(notice).not.toContainText("Stop");
      await stop.click();
      await expect(page.getByLabel("Run status")).toHaveText(/Stopped/);
    } finally {
      server.close();
    }
  });

  test("three messages at once, more than a browser keeps alive", async ({
    page,
  }) => {
    test.setTimeout(60_000);
    await signIn(page);
    // Three bytes a character: each body is under 8,000 characters and over 22,000 bytes, and 64 KiB is the limit.
    const long = "அ".repeat(7900);
    const urls = [];
    for (let at = 0; at < 3; at++) urls.push(await createConversation(page));
    const server = await busyServer();
    try {
      await page.goto(server.origin + (urls[0] ?? ""));
      server.busy(/^POST messages$/);
      for (const [at, url] of urls.entries()) {
        if (at) await page.locator(`a[href="${url}"]`).first().click();
        await expect(page).toHaveURL(new RegExp(`${url}$`));
        await expect(box(page)).toBeEnabled();
        const asked = page.waitForRequest(
          (one) => one.url().includes(url.slice(3)) && one.method() === "POST",
        );
        await box(page).fill(long);
        await box(page).press("Enter");
        await asked;
      }
      await expect
        .poll(() => server.heard, { timeout: 10_000 })
        .toEqual(["POST messages", "POST messages", "POST messages"]);
    } finally {
      server.close();
    }
  });

  for (const back of ["at once", "later"])
    test(`a message refused after its person left is in its box, not lost; back ${back}`, async ({
      page,
    }) => {
      await signIn(page);
      const url = await createConversation(page);
      const server = await busyServer();
      try {
        await page.goto(server.origin + url);
        server.busy(/^POST messages$/, 409);
        const asked = page.waitForRequest((one) => one.method() === "POST");
        await box(page).fill(TEXT);
        await box(page).press("Enter");
        await asked;
        await page.getByRole("link", { name: "Channels" }).first().click();
        await expect(page).toHaveURL(/\/channels$/);
        const notice = page.getByRole("region", { name: "Notifications" });
        if (back === "at once") {
          await page.goBack();
          await box(page).fill("And two tables");
          await expect(box(page)).toHaveValue(`${TEXT}\n\nAnd two tables`);
          await expect(notice).toContainText("back in its box");
        } else {
          await expect(notice).toContainText("back in its box");
          await notice.getByRole("link", { name: "Open task" }).click();
          await expect(box(page)).toHaveValue(TEXT);
        }
        await expect(page.getByRole("article")).toHaveCount(0);
        expect(server.heard).toEqual(["POST messages"]);
        // It can be sent as ever, and is then in the task and nowhere else.
        server.busy(null);
        await box(page).press("Enter");
        await expect(page.getByRole("article").getByText(TEXT)).toHaveCount(1);
        await expect(box(page)).toHaveValue("");
      } finally {
        server.close();
      }
    });

  test("a message without a clear answer is asked for again, and is in the task once", async ({
    page,
  }) => {
    await signIn(page);
    const url = await createConversation(page);
    const server = await busyServer();
    try {
      await page.goto(server.origin + url);
      server.busy(/^POST messages$/, 502);
      await box(page).fill(TEXT);
      const asked = page.waitForRequest((one) => one.method() === "POST");
      await box(page).press("Enter");
      await asked;
      await page.getByRole("link", { name: "Channels" }).first().click();
      await expect.poll(() => server.heard).toEqual(["POST messages"]);
      server.busy(null);
      const again = await page.waitForResponse(
        (one) => one.url().endsWith("/messages") && one.status() === 202,
      );
      expect(again.ok()).toBe(true);
      await page.goBack();
      await expect(page.getByRole("article").getByText(TEXT)).toHaveCount(1);
      await expect(box(page)).toHaveValue("");
      await expect(
        page.getByRole("region", { name: "Notifications" }),
      ).not.toContainText("box");
    } finally {
      server.close();
    }
  });

  test("New task loaded again while its task is made keeps its text", async ({
    page,
  }) => {
    await signIn(page);
    const server = await busyServer();
    try {
      await page.goto(`${server.origin}/`);
      await expect(box(page)).toBeEnabled();
      await box(page).fill(TEXT);
      server.busy(/^POST conversations$/);
      const asked = page.waitForRequest((one) => one.method() === "POST");
      await box(page).press("Enter");
      await asked;
      await page.reload();
      await expect(box(page)).toHaveValue(TEXT);
      await expect
        .poll(() => server.heard)
        .toEqual(["POST conversations dropped"]);
    } finally {
      server.close();
    }
  });
});
