import { capture } from "./evidence";
import { NEARLY_UP } from "./front/stays.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-407 (backs WEB-U-966 and WEB-U-967; found on 31 Dec 2026): a watching task's answer ended at its 30 minutes, the
// page said that the task had run out of time, and nothing said that the watcher goes on.
const CUT = "This answer reached its time limit.";
const GOES_ON =
  "The watcher is still running. Its next report starts the next answer.";

const fits = (page: Page) =>
  page.evaluate(
    () => document.documentElement.scrollWidth <= window.innerWidth,
  );

for (const width of [1280, 390])
  test(`WEB-E2E-407 an answer near its time limit and at it ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: 844 });
    await signIn(page);
    await page.goto(await createConversation(page));
    const input = page.getByLabel("Message", { exact: true });
    const send = async (text: string) => {
      await input.fill(text);
      await input.press("Enter");
    };
    await send("Start a watcher");
    await expect(page.locator(".watchers-bar")).toBeVisible();
    await send("Fail with budget budget.wall_clock");
    const end = page.locator(".turn-outcome").last();
    await expect(end).toContainText(CUT);
    await expect(end).toContainText(GOES_ON);
    await expect(end).toBeInViewport({ ratio: 1 });
    expect(await fits(page)).toBe(true);
    await capture(page, `time-limit-watcher-${width}`);

    // The next answer: the sentence about the watcher leaves the older one, and the notice speaks in minutes.
    await send(NEARLY_UP);
    const notice = page.getByText("24 of its 30 minutes");
    await expect(notice).toBeVisible();
    await expect(page.getByText(CUT)).toBeVisible();
    await expect(page.getByText(GOES_ON)).toHaveCount(0);
    await expect(page.getByText("1,460")).toHaveCount(0);
    await expect(notice).toBeInViewport({ ratio: 1 });
    expect(await fits(page)).toBe(true);
    await capture(page, `time-limit-nearly-up-${width}`);
  });
