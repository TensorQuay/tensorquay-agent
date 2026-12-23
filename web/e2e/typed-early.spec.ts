// TEST: WEB-E2E-229
// In Chromium; typed-early-webkit.spec.ts runs the same cases in WebKit. The steps are in typed-early.ts.
import { test } from "@playwright/test";

import { typedEarly } from "./typed-early";

for (const path of ["/login", "/setup"] as const)
  test(`WEB-E2E-229 what was typed on ${path} before the page was live stays and is sent, in chromium`, async ({
    page,
  }) => {
    await typedEarly(page, "chromium", path);
  });
