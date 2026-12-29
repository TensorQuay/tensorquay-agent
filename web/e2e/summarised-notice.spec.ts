import { capture } from "./evidence";
import { EVERY_ITEM } from "./front/every-item.mjs";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-371: when the agent has summarised a long task's earlier steps, the person reads so in the conversation, once,
// as it happens and after a reload; on a phone and on a computer. The summary's own words are the agent's, not shown.
for (const width of [390, 1440])
  test(`WEB-E2E-371 the notice that earlier steps were summarised ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 900 });
    await signIn(page);
    await page.goto(await createConversation(page));
    const box = page.getByRole("textbox", { name: "Message", exact: true });
    await box.fill(EVERY_ITEM);
    await box.press("Enter");
    const transcript = page.getByRole("region", {
      name: "Transcript",
      exact: true,
    });
    const notice = transcript.getByText("Earlier steps summarised", {
      exact: true,
    });
    await expect(notice).toHaveCount(1, { timeout: 30_000 });
    await notice.scrollIntoViewIfNeeded();
    await expect(notice).toBeInViewport();
    await capture(page, `summarised-notice-${width}`);
    await page.reload();
    await expect(notice).toHaveCount(1);
  });
