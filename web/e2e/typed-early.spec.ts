// TEST: WEB-E2E-229
// In Chromium; typed-early-webkit.spec.ts runs the same cases in WebKit. The steps are in typed-early.ts.
import { test } from "./test";
import {
  keptAndTypedEarly,
  messageTypedEarly,
  nothingFromTheLastPerson,
  typedEarly,
} from "./typed-early";

for (const path of ["/login", "/setup"] as const)
  test(`WEB-E2E-229 what was typed on ${path} before the page was live stays and is sent, in chromium`, async ({
    page,
  }) => {
    await typedEarly(page, "chromium", path);
  });

test("WEB-E2E-229 a message typed on New task before the page was live stays and is sent, in chromium", async ({
  page,
}) => {
  await messageTypedEarly(page, "chromium");
});

test("WEB-E2E-229 a kept message and one typed on New task before the page was live both stay, in chromium", async ({
  page,
}) => {
  await keptAndTypedEarly(page, "chromium");
});

test("WEB-E2E-229 Back never shows a message to the next person signed in, in chromium", async ({
  page,
}) => {
  await nothingFromTheLastPerson(page, "chromium");
});
