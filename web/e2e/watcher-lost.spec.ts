import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-240 (backs WEB-U-745, 18.6.2): a sandbox lost while the server was away takes its watcher without a notice;
// only the watcher's own last message tells it. The open page stops saying "Watching" then, without a reload.
test("WEB-E2E-240 Watching goes when a watcher's own message says that it ended", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("Start a watcher");
  await input.press("Enter");
  const bar = page.locator(".watchers-bar");
  await expect(bar).toContainText("/workspace/watch-chat.sh");
  const lost = await page.request.post(
    `/api/v1/conversations/${url.split("/").at(-1)}/_fixture/watcher-lost`,
  );
  expect(lost.status()).toBe(204);
  await expect(page.getByRole("article", { name: "Watcher w1" })).toBeVisible();
  await page.waitForTimeout(2_000);
  await capture(page, "watching-after-its-sandbox-was-lost");
  await expect(bar).toHaveCount(0);
});
