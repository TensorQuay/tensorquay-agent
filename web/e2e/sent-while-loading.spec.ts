import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-175: a message sent to a working task while its page still loads is listed as waiting for the agent before
// the history is there, and stays listed. The fake front's 100-turn task is opened in a second tab on a slowed
// connection, so its history takes seconds. On 2dcc101df the box emptied and the page showed the message nowhere for
// 3.4 s.
for (const width of [1280, 320])
  test(`WEB-E2E-175 a message sent while a working task loads stays in view (${width} px)`, async ({
    page,
    context,
  }) => {
    test.setTimeout(240_000);
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill("Load the long transcript");
    await input.press("Enter");
    const end = { name: "Report 100" };
    await expect(page.getByRole("heading", end)).toBeAttached({
      timeout: 60_000,
    });
    await expect(
      page.getByRole("button", { name: "Stop", exact: true }),
    ).toHaveCount(0);
    await input.fill("Wait for cancellation");
    await input.press("Enter");
    await expect(
      page.getByRole("button", { name: "Stop", exact: true }),
    ).toBeVisible();

    const reader = await context.newPage();
    await reader.setViewportSize({ width, height: 800 });
    const network = await context.newCDPSession(reader);
    await network.send("Network.enable");
    await network.send("Network.emulateNetworkConditions", {
      offline: false,
      latency: 20,
      downloadThroughput: 512 * 1024,
      uploadThroughput: 512 * 1024,
    });
    await reader.goto(url);
    const text = "Also list the tests.";
    const box = reader.getByRole("textbox", { name: "Message", exact: true });
    await box.fill(text);
    // Each frame, once painted, from the first that lists the message: whether the page still does.
    await reader.evaluate((wanted) => {
      const gone: number[] = [];
      let seen = false;
      (window as unknown as { __gone: number[] }).__gone = gone;
      const paint = new MessageChannel();
      paint.port1.onmessage = () => {
        const list = document.querySelector(
          '[aria-label="Messages waiting for the agent"]',
        );
        const there = list?.textContent?.includes(wanted) ?? false;
        if (there) seen = true;
        else if (seen) gone.push(Math.round(performance.now()));
      };
      const tick = () => {
        paint.port2.postMessage(0);
        requestAnimationFrame(tick);
      };
      requestAnimationFrame(tick);
    }, text);
    await box.press("Enter");
    const waiting = reader.getByRole("list", {
      name: "Messages waiting for the agent",
    });
    // In the waiting block, in the person's words alone (design note waiting-messages, 18.6.0).
    await expect(
      waiting.getByRole("listitem"),
      "listed while the history loads",
    ).toHaveText(["Also list the tests."], { timeout: 1_500 });
    await expect(reader.getByRole("heading", end)).toHaveCount(0);
    await expect(reader.getByRole("heading", end)).toBeAttached({
      timeout: 60_000,
    });
    await reader.waitForTimeout(500);
    await expect(waiting.getByRole("listitem")).toHaveCount(1);
    const gone = await reader.evaluate(
      () => (window as unknown as { __gone: number[] }).__gone.length,
    );
    expect(gone, "frames that lost the listed message").toBe(0);
  });
