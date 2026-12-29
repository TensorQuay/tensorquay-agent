// TEST: WEB-E2E-195
// In Chromium; page-not-live-webkit.spec.ts runs the same cases in WebKit. The steps are in page-not-live.ts.
import { expect, test } from "@playwright/test";

import {
  cutOnce,
  inEngine,
  liveWithoutNote,
  noteThenWayBack,
  opensLive,
  preloadedScript,
  signIn,
} from "./page-not-live";

test.describe("WEB-E2E-195 a page that never goes live, in chromium", () => {
  test.beforeEach(({ page }) => inEngine(page, "chromium"));

  test("the note comes after 10 s, not before, and names a way back", async ({
    page,
  }) => {
    await noteThenWayBack(page, "chromium");
  });

  // 30 Dec 2026: on GitHub's machine a suite's sign-in stared at the waiting button for five minutes.
  test("the suites' own sign-in takes its link, once", async ({ page }) => {
    await cutOnce(page, await preloadedScript(page));
    await opensLive(page, "/login");
    await expect(signIn(page)).toBeEnabled();
    expect(test.info().annotations.map(({ type }) => type)).toContain(
      "a script file was lost",
    );
  });

  test("a page that goes live never shows it", async ({ page }) => {
    await liveWithoutNote(page, "chromium");
  });
});
