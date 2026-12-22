// TEST: WEB-E2E-195
// In WebKit; page-not-live.spec.ts runs the same cases in Chromium. The steps are in page-not-live.ts.
import { test } from "@playwright/test";

import { inEngine, liveWithoutNote, noteThenWayBack } from "./page-not-live";

test.use({ browserName: "webkit" });

test.describe("WEB-E2E-195 a page that never goes live, in webkit", () => {
  test.beforeEach(({ page }) => inEngine(page, "webkit"));

  test("the note comes after 10 s, not before, and names a way back", async ({
    page,
  }) => {
    await noteThenWayBack(page, "webkit");
  });

  test("a page that goes live never shows it", async ({ page }) => {
    await liveWithoutNote(page, "webkit");
  });
});
