import { createConversation, signIn } from "./session";
import { slowLine } from "./slow-line";
import { expect, test } from "./test";

const STOPS = /\/runs\/([^/]+)\/(cancel|send-now)$/;

// WEB-E2E-180: Stop stops the run that goes, also while a long history still loads (found on 16 Dec 2026 by using a
// slow line as a person does). A task's history replays from its first event; the page took Stop's run from whichever
// run was passing by, and the runtime drops a cancel for a run that isn't going: the person had pressed Stop and the
// agent worked on. Pressed as soon as Stop shows, after the page has given up holding the history back, and after the
// line was gone for a moment, when the browser itself opens the stream again in the middle of the history.
for (const width of [1280, 320])
  for (const [when, wait, cut] of [
    ["as soon as it shows", 0, null],
    ["while the history scrolls in", 11_500, null],
    ["after the line was gone for a moment", 11_500, 5_000],
  ] as const)
    test(`WEB-E2E-180 Stop pressed ${when} stops the run that goes (${width} px)`, async ({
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
      await expect(
        page.getByRole("heading", { name: "Report 100" }),
      ).toBeAttached({ timeout: 60_000 });
      await input.fill("Hold activity");
      await input.press("Enter");
      const working = page.getByLabel("Run status");
      await expect(working).toHaveText(/Working/);

      const reader = await context.newPage();
      await reader.setViewportSize({ width, height: 800 });
      const aimed: string[] = [];
      reader.on("request", (request) => {
        const run = STOPS.exec(new URL(request.url()).pathname);
        if (run) aimed.push(run[1]!);
      });
      const line = await slowLine();
      const task = line.origin + url;
      // The page's own code is in the browser's cache, as for anyone who has used the app before.
      await reader.goto(task);
      await expect(
        reader.getByRole("heading", { name: "Report 100" }),
      ).toBeAttached({ timeout: 60_000 });
      await reader.goto("about:blank");
      // The 100-turn history (10,000 events, about 2 MB) now takes longer than the page holds it back.
      line.limit(100 * 1024);
      const from = Date.now();
      await reader.goto(task);
      const stop = reader.getByRole("button", { name: "Stop", exact: true });
      await expect(stop).toBeVisible({ timeout: 8_000 });
      // Until the history is in, the header says what goes on now, never how an old run went.
      const words = new Set<string>();
      let gone = false;
      while (Date.now() - from < wait) {
        if (cut !== null && !gone && Date.now() - from > cut) {
          gone = true;
          line.cut();
        }
        words.add(await reader.getByLabel("Run status").innerText());
        await expect(stop).toBeVisible({ timeout: 100 });
        await reader.waitForTimeout(200);
      }
      for (const word of words) expect(word).toMatch(/^Working/);
      await expect(
        reader.getByRole("heading", { name: "Report 100" }),
        "the history is still loading when Stop is pressed",
      ).toHaveCount(0);
      await stop.click();
      await expect(working, "the agent stopped").toHaveText(/Stopped/, {
        timeout: 15_000,
      });
      expect(aimed, "the run that Stop went out for").toEqual(["run-101"]);
      await expect(reader.getByLabel("Run status")).toHaveText(/Stopped/, {
        timeout: 120_000,
      });
      line.close();
    });
