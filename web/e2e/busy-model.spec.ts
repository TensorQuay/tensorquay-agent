import { capture } from "./evidence";
import { BUSY } from "./front/stays.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-406 (backs WEB-U-958 and WEB-U-959; found on 1 Jan 2027): a task that waited for a busy model server read
// "Waiting for the model to start answering…", and when it gave up nothing said how long the server wanted to be left alone.
const open = async (page: Page, width: number, text: string) => {
  await page.setViewportSize({ width, height: 844 });
  await signIn(page);
  await page.goto(await createConversation(page));
  const input = page.getByLabel("Message", { exact: true });
  await input.fill(text);
  await input.press("Enter");
};
const fits = (page: Page) =>
  page.evaluate(
    () => document.documentElement.scrollWidth <= window.innerWidth,
  );

for (const width of [1280, 390]) {
  test(`WEB-E2E-406 a wait for a busy model server counts down ${width}`, async ({
    page,
  }) => {
    await open(page, width, BUSY);
    const group = page.getByRole("group", { name: "Activity" });
    const line = group.getByText(
      /^The model server is busy; trying again in \d+ s\.$/,
    );
    await expect(line).toBeVisible();
    const left = async () =>
      Number(/in (\d+) s/.exec(await line.innerText())?.[1]);
    const first = await left();
    expect(first).toBeLessThanOrEqual(30);
    await expect.poll(left).toBeLessThanOrEqual(first - 2);
    await expect(group).toContainText("All places are taken");
    await expect(group).not.toContainText("Waiting for the model");
    await expect(page.getByRole("button", { name: "Stop" })).toBeVisible();
    expect(await fits(page)).toBe(true);
    await capture(page, `busy-model-${width}`);
  });

  test(`WEB-E2E-406 a server that asks for ten minutes is named with its time ${width}`, async ({
    page,
  }) => {
    const sent: string[] = [];
    page.on("request", (request) => {
      if (request.method() === "POST" && request.url().endsWith("/messages"))
        sent.push(request.postData() ?? "");
    });
    await open(
      page,
      width,
      "Fail with provider_error rate_limited: asked to wait 600 s",
    );
    await expect(page.getByLabel("Run status")).toHaveText(
      "Failed: The model server is limiting requests",
    );
    const outcome = page.locator(".turn-outcome");
    await expect(outcome).toContainText(
      "It asked to wait 10 min. Try again after that, or choose another model.",
    );
    await expect(outcome).not.toContainText("600 s");
    expect(await fits(page)).toBe(true);
    // Try again is there at once, also before the ten minutes are over: one press asks once.
    const again = page.getByRole("button", {
      name: "Try again: asks the agent once more",
    });
    await expect(again).toBeInViewport();
    await capture(page, `busy-model-asked-${width}`);
    await again.click();
    await expect(page.getByLabel("Run status")).toHaveText(/^Done/);
    await expect(again).toHaveCount(0);
    expect(sent).toHaveLength(2);
    expect(sent[1]).toContain("Please try again.");
  });
}
