import { devices } from "@playwright/test";

import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-157 (backs WEB-U-567; the owner's phone, 11 Dec 2026): on an iPhone the transcript stopped following as soon
// as a message was sent and showed "Jump to latest · 445 new", though nobody had scrolled. WebKit put the view at the
// transcript's top in the update where the sent message replaced its pending copy. In WebKit at an iPhone's size, with
// touch, a long message sent and its answer streamed must keep the latest line in view the whole time. Under load,
// WebKit also lifted the view 72 px as a placeholder gave way to its tool card (CI, 11 Dec): following must hold then.

// The phone's size, touch and user agent, in WebKit (its own browser type is a project's setting, not a test's).
const iphone = { ...devices["iPhone 15"] };
delete (iphone as { defaultBrowserType?: string }).defaultBrowserType;
test.use({ ...iphone, browserName: "webkit" });

test("WEB-E2E-157 a phone's WebKit follows the answer from the moment a message is sent", async ({
  page,
}) => {
  await signIn(page);
  await page.goto(await createConversation(page));
  // Where the view is after each change, as the reader sees it. This observer is made after the page's own, so in each
  // frame it runs after the page has followed. A sample taken between frames can find content that has grown but not
  // yet been followed, which is never drawn: under load in CI one found 69 px below, though nothing had paused.
  await page
    .getByRole("region", { name: "Transcript", exact: true })
    .evaluate((element) => {
      const drawn: number[] = [];
      (window as unknown as { drawn: number[] }).drawn = drawn;
      const observer = new ResizeObserver(() =>
        drawn.push(
          element.scrollHeight - element.clientHeight - element.scrollTop,
        ),
      );
      observer.observe(element);
      const column = element.querySelector(".transcript-column");
      if (column) observer.observe(column);
    });
  // A message taller than the screen, as the owner's was: its pending copy fills the view when it is replaced.
  await page
    .getByLabel("Message", { exact: true })
    .fill(`Stream Markdown ${"unbroken".repeat(400)}`);
  await page.getByRole("button", { name: "Send" }).click();
  const region = page.getByRole("region", { name: "Transcript", exact: true });
  const seen: { jump: boolean; status: string }[] = [];
  const start = Date.now();
  for (;;) {
    const sample = await region.evaluate(() => ({
      jump: Boolean(document.querySelector(".follow-controls")),
      status:
        document.querySelector('[aria-label="Run status"]')?.textContent ?? "",
    }));
    seen.push(sample);
    if (/^Done/.test(sample.status)) break;
    expect(Date.now() - start, "the answer finishes").toBeLessThan(30_000);
    await page.waitForTimeout(100);
  }
  await capture(page, "transcript-phone-webkit-done");
  expect(seen.length, "sampled while it streamed").toBeGreaterThan(1);
  expect(
    seen.filter((sample) => sample.jump),
    "Jump to latest never shows",
  ).toEqual([]);
  const drawn = await page.evaluate(
    () => (window as unknown as { drawn: number[] }).drawn,
  );
  expect(drawn.length, "the answer grew the transcript").toBeGreaterThan(5);
  expect(
    drawn.filter((below) => below > 24),
    "the latest line stays in view after every change",
  ).toEqual([]);
  await expect(
    page.getByText("End of streamed answer.", { exact: true }),
  ).toBeInViewport();
});
