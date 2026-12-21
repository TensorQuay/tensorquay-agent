// TEST: WEB-E2E-195
// In Chromium; page-not-live-webkit.spec.ts runs the same cases in WebKit. The steps are in page-not-live.ts.
import { test } from "@playwright/test";

import { inEngine, liveWithoutNote, noteThenWayBack } from "./page-not-live";

test.describe("WEB-E2E-195 a page that never goes live, in chromium", () => {
  test.beforeEach(({ page }) => inEngine(page, "chromium"));

  test("the note comes after 10 s, not before, and names a way back", async ({
    page,
  }) => {
    await noteThenWayBack(page, "chromium");
  });

  test("a page that goes live never shows it", async ({ page }) => {
    await liveWithoutNote(page, "chromium");
  });
});
