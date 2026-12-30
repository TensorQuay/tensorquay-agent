import { PRICING } from "./channel-page";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-183: an installation behind a company's own HTTPS proxy (deploy/README.md asks for one for access from
// outside) while the gateway restarts, as at an upgrade. The proxy answers 502 meanwhile, and a browser gives an event
// stream up for good at any such answer. The page then asked whether the person was still signed in, and when that
// failed too, the whole task gave way to "The server had a problem. Please try again.", with what the person had typed
// (found on 16 Dec 2026).
test("WEB-E2E-183 an open task comes back by itself after a proxy answered for the gateway", async ({
  page,
  browserName,
}) => {
  test.skip(
    browserName === "webkit",
    "Playwright doesn't answer for WebKit's event streams: proxy-restart-webkit.spec.ts",
  );
  test.setTimeout(120_000);
  await signIn(page);
  const path = await createConversation(page);
  await page.goto(path);
  const box = page.getByRole("textbox", { name: "Message", exact: true });
  await expect(box).toBeEnabled();
  await box.fill("Review the workspace");
  await box.press("Enter");
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/);
  await box.fill("Not sent yet");

  const bad = (route: import("@playwright/test").Route) =>
    route.fulfill({ status: 502, body: "Bad Gateway" });
  await page.route("**/api/**", bad);
  const id = path.split("/").pop() ?? "";
  const refused = page.waitForResponse(
    (response) =>
      response.url().includes("stream=1") && response.status() === 502,
  );
  const restarted = await page.request.post(
    `/__fake/restart?conversation=${encodeURIComponent(id)}`,
  );
  expect(restarted.status()).toBe(204);
  await refused;
  await page.waitForTimeout(12_000);
  await expect(page.getByText("Reconnecting to the task…")).toBeVisible();
  await expect(page.getByText("The live connection is closed.")).toHaveCount(0);
  await expect(box).toHaveValue("Not sent yet");
  // Back at the window, the page asks for the models and the environments again: without an answer it keeps its lists,
  // and nothing lies over the conversation.
  const lists = ["models", "templates"].map((list) =>
    page.waitForResponse((response) =>
      response.url().endsWith(`/api/v1/${list}`),
    ),
  );
  await page.clock.setFixedTime(Date.now() + 120_000);
  await page.evaluate(() =>
    document.dispatchEvent(new Event("visibilitychange", { bubbles: true })),
  );
  await Promise.all(lists);
  await page.waitForTimeout(1_000);
  await expect(
    page.getByRole("button", { name: /^Reload environments$/ }),
  ).toHaveCount(0);
  await expect(page.getByRole("main").getByRole("alert")).toHaveCount(0);
  // Sent meanwhile: what is said fits a server that isn't there, and the text is back in its box.
  await box.press("Enter");
  await expect(
    page.getByText(/Retry to check whether your message arrived/).first(),
  ).toBeVisible();
  await expect(page.getByText(/The gateway refused this/)).toHaveCount(0);
  await expect(box).toHaveValue("Not sent yet");

  await page.unroute("**/api/**", bad);
  await expect(page.getByText("Reconnecting to the task…")).toHaveCount(0, {
    timeout: 45_000,
  });
  await expect(box).toHaveValue("Not sent yet");
  // Enter again: the message goes out, the page follows the task, and nothing is left of the failure.
  await box.press("Enter");
  await expect(
    page.getByRole("article", { name: "Your message" }).last(),
  ).toContainText("Not sent yet");
  await expect(box).toHaveValue("");
  await expect(page.getByRole("button", { name: /^Worked for / })).toHaveCount(
    2,
    { timeout: 20_000 },
  );
  await expect(page.getByRole("alert").filter({ hasText: /\S/ })).toHaveCount(
    0,
  );
});

test("WEB-E2E-183 a task deleted in another window meanwhile says that it is gone", async ({
  page,
}) => {
  test.setTimeout(60_000);
  await signIn(page);
  const path = await createConversation(page);
  await page.goto(path);
  await expect(
    page.getByRole("textbox", { name: "Message", exact: true }),
  ).toBeEnabled();
  const id = path.split("/").pop() ?? "";
  const bad = (route: import("@playwright/test").Route) =>
    route.fulfill({ status: 502, body: "Bad Gateway" });
  await page.route("**/api/**", bad);
  await page.request.post(
    `/__fake/restart?conversation=${encodeURIComponent(id)}`,
  );
  await expect(page.getByText("Reconnecting to the task…")).toBeVisible();
  const deleted = await page.request.delete(`/api/v1/conversations/${id}`, {
    headers: { origin: new URL(page.url()).origin },
  });
  expect(deleted.ok()).toBe(true);
  await page.unroute("**/api/**", bad);
  await expect(
    page.getByText("This task doesn't exist, or you can't open it."),
  ).toBeVisible({ timeout: 20_000 });
});

// The second half of WEB-E2E-183: a laptop wakes with a channel open and a post half written, and the page reads the
// channel again before the Wi-Fi is back. The whole channel gave way to "The channel could not be opened.", and stayed
// so once the line was there.
for (const [name, answer] of [
  ["the line is down", null],
  ["a proxy answers for the gateway", 502],
] as const)
  test(`WEB-E2E-183 an open channel stays, with the post being written, when ${name} as the reader comes back`, async ({
    page,
  }) => {
    await signIn(page);
    await page.goto(PRICING);
    const box = page.getByLabel("Post to the channel").getByRole("textbox");
    await box.fill("Not sent yet");
    const bad = (route: import("@playwright/test").Route) =>
      answer === null
        ? route.abort("internetdisconnected")
        : route.fulfill({ status: answer, body: "Bad Gateway" });
    const channel = (url: string) => new URL(url).pathname.endsWith(PRICING);
    let failed = false;
    page.on("requestfailed", (request) => {
      failed ||= answer === null && channel(request.url());
    });
    page.on("response", (response) => {
      failed ||= response.status() === answer && channel(response.url());
    });
    await page.route("**/api/**", bad);
    // What the browser says as the reader comes back to the window; unlike the window's own, it bubbles. Said until a read
    // of the channel has failed: beside one that is going on, as its stream has just opened, the page starts no second.
    await expect
      .poll(
        async () => {
          await page.evaluate(() =>
            document.dispatchEvent(
              new Event("visibilitychange", { bubbles: true }),
            ),
          );
          return failed;
        },
        { timeout: 20_000, intervals: [500] },
      )
      .toBe(true);
    await page.waitForTimeout(2_000);
    await expect(box).toHaveValue("Not sent yet");
    await expect(
      page.getByText("The channel could not be opened."),
    ).toHaveCount(0);
    await page.unroute("**/api/**", bad);
    await box.press("End");
    await box.pressSequentially(", and now it is");
    await page
      .getByLabel("Post to the channel")
      .getByRole("button", { name: "Send" })
      .click();
    await expect(
      page.getByRole("article").getByText("Not sent yet, and now it is"),
    ).toBeVisible();
    await expect(box).toHaveValue("");
  });
