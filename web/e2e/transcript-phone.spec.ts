import { devices } from "@playwright/test";

import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-157 (backs WEB-U-567; the owner's phone, 11 Dec 2026): on an iPhone the transcript stopped following as soon
// as a message was sent and showed "Jump to latest · 445 new", though nobody had scrolled. WebKit put the view at the
// transcript's top in the update where the sent message replaced its pending copy. In WebKit at an iPhone's size, with
// touch, a long message sent and its answer streamed must keep the latest line in view the whole time.

// The phone's size, touch and user agent, in WebKit (its own browser type is a project's setting, not a test's).
const iphone = { ...devices["iPhone 15"] };
delete (iphone as { defaultBrowserType?: string }).defaultBrowserType;
test.use({ ...iphone, browserName: "webkit" });

test("WEB-E2E-157 a phone's WebKit follows the answer from the moment a message is sent", async ({
  page,
}) => {
  await signIn(page);
  await page.goto(await createConversation(page));
  // A message taller than the screen, as the owner's was: its pending copy fills the view when it is replaced.
  await page
    .getByLabel("Message", { exact: true })
    .fill(`Stream Markdown ${"unbroken".repeat(400)}`);
  await page.getByRole("button", { name: "Send" }).click();
  const region = page.getByRole("region", { name: "Transcript", exact: true });
  const seen: { below: number; jump: boolean; status: string }[] = [];
  const start = Date.now();
  for (;;) {
    const sample = await region.evaluate((element) => ({
      below: element.scrollHeight - element.clientHeight - element.scrollTop,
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
  expect(seen.length, "sampled while it streamed").toBeGreaterThan(5);
  expect(
    seen.filter((sample) => sample.jump),
    "Jump to latest never shows",
  ).toEqual([]);
  expect(
    Math.max(...seen.map((sample) => sample.below)),
    "the latest line stays in view",
  ).toBeLessThanOrEqual(24);
  await expect(
    page.getByText("End of streamed answer.", { exact: true }),
  ).toBeInViewport();
});
