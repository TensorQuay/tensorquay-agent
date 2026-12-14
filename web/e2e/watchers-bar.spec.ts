import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Locator } from "./test";

const style = (locator: Locator, property: string) =>
  locator.evaluate(
    (element, name) => getComputedStyle(element).getPropertyValue(name),
    property,
  );
const NONE = "rgba(0, 0, 0, 0)";

// WEB-E2E-162 (ADR-0042; the 18.5.0 live check): with a task's watchers shown, the transcript scrolls under the Watching
// bar, so the hairline that appears once it scrolls (UI-GUIDELINES, Conversation bar) is under that bar, across the main
// area like the conversation bar's, and none between the two bars; at the top neither has one. Without it a cut line of
// text peeked under the bar.
test("WEB-E2E-162 the hairline moves under the Watching bar once the transcript scrolls under it", async ({
  page,
}) => {
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("Load the long transcript");
  await input.press("Enter");
  await expect(page.getByRole("heading", { name: "Report 100" })).toBeAttached({
    timeout: 60_000,
  });
  await input.fill("Start a watcher");
  await input.press("Enter");
  const bar = page.locator(".watchers-bar");
  await expect(bar).toContainText("/workspace/watch-chat.sh");
  const header = page.locator(".conversation-bar");
  const section = page.locator(".conversation-page");
  const scroll = page.locator(".transcript-scroll");
  await scroll.evaluate((element) => {
    element.scrollTop = element.scrollHeight;
    element.dispatchEvent(new Event("scroll"));
  });
  await expect(section).toHaveAttribute("data-scrolled", "true");
  await expect.poll(() => style(bar, "border-bottom-color")).not.toBe(NONE);
  expect(await style(bar, "border-bottom-width")).toBe("1px");
  expect(await style(header, "border-bottom-color")).toBe(NONE);
  const [barBox, headerBox] = [
    await bar.boundingBox(),
    await header.boundingBox(),
  ];
  expect(barBox && headerBox).toBeTruthy();
  expect(
    Math.abs((barBox?.width ?? 0) - (headerBox?.width ?? 0)),
  ).toBeLessThanOrEqual(1);
  expect(Math.abs((barBox?.x ?? 0) - (headerBox?.x ?? 0))).toBeLessThanOrEqual(
    1,
  );
  await capture(page, "watchers-bar-scrolled");
  await scroll.evaluate((element) => {
    element.scrollTop = 0;
    element.dispatchEvent(new Event("scroll"));
  });
  await expect(section).toHaveAttribute("data-scrolled", "false");
  await expect.poll(() => style(bar, "border-bottom-color")).toBe(NONE);
  expect(await style(header, "border-bottom-color")).toBe(NONE);
});
