import { PRICING } from "./channel-page";
import { createConversation, signIn } from "./session";
import { slowLine } from "./slow-line";
import { expect, test } from "./test";

// WEB-E2E-182: a line that drops in the middle of an event, in Safari's engine, as on a phone that leaves the Wi-Fi
// (found on 16 Dec 2026). WebKit keeps the half it has and glues the next stream's first event onto it. A task's page
// gave up there ("invalid event. Reload to retry."), and its Stop went out for an old run; a channel's page passed over
// somebody's message.
test.use({ browserName: "webkit", viewport: { width: 393, height: 660 } });

test("WEB-E2E-182 a task goes on after the line dropped in the middle of an event, and Stop stops the agent", async ({
  page,
  context,
}) => {
  test.setTimeout(180_000);
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.fill("Load the long transcript");
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Report 100" })).toBeAttached({
    timeout: 60_000,
  });
  await input.fill("Hold activity");
  await input.press("Enter");
  const working = page.getByLabel("Run status");
  await expect(working).toHaveText(/Working/);

  const reader = await context.newPage();
  const line = await slowLine();
  await reader.goto(line.origin + url);
  await expect(
    reader.getByRole("heading", { name: "Report 100" }),
  ).toBeAttached({ timeout: 60_000 });
  await reader.goto("about:blank");
  line.limit(100 * 1024);
  await reader.goto(line.origin + url);
  const stop = reader.getByRole("button", { name: "Stop", exact: true });
  await expect(stop).toBeVisible({ timeout: 8_000 });
  await reader.waitForTimeout(3_000);
  line.tear();
  await reader.waitForTimeout(5_000);
  await expect(reader.getByText("invalid event")).toHaveCount(0);
  await stop.click();
  await expect(working, "the agent stopped").toHaveText(/Stopped/, {
    timeout: 15_000,
  });
  // The whole history comes, and the page with it.
  await expect(reader.getByLabel("Run status")).toHaveText(/Stopped/, {
    timeout: 60_000,
  });
  await expect(
    reader.getByRole("heading", { name: "Report 100" }),
  ).toBeAttached({ timeout: 60_000 });
  line.close();
});

test("WEB-E2E-182 a channel's message shows after the line dropped in the middle of it", async ({
  page,
  context,
}) => {
  await signIn(page);
  const reader = await context.newPage();
  const line = await slowLine();
  await reader.goto(line.origin + PRICING);
  const input = page.getByLabel("Post to the channel").getByRole("textbox");
  await page.goto(PRICING);
  await expect(input).toBeEnabled();
  const said = `The new prices start on Monday ${String(Date.now())}.`;
  await expect(
    reader.getByLabel("Post to the channel").getByRole("textbox"),
  ).toBeEnabled();
  await reader.waitForTimeout(1_000);
  line.tear();
  await input.fill(said);
  await page
    .getByLabel("Post to the channel")
    .getByRole("button", { name: "Send" })
    .click();
  await expect(page.getByRole("article").getByText(said)).toBeVisible();
  await expect(reader.getByRole("article").getByText(said)).toBeVisible({
    timeout: 20_000,
  });
  line.close();
});
