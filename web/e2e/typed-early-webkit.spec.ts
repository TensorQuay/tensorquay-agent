// TEST: WEB-E2E-229
// In WebKit; typed-early.spec.ts runs the same cases in Chromium. The steps are in typed-early.ts.
import { test } from "./test";
import {
  keptAndTypedEarly,
  messageTypedEarly,
  nothingFromTheLastPerson,
  typedEarly,
} from "./typed-early";

test.use({ browserName: "webkit" });

for (const path of ["/login", "/setup"] as const)
  test(`WEB-E2E-229 what was typed on ${path} before the page was live stays and is sent, in webkit`, async ({
    page,
  }) => {
    await typedEarly(page, "webkit", path);
  });

test("WEB-E2E-229 a message typed on New task before the page was live stays and is sent, in webkit", async ({
  page,
}) => {
  await messageTypedEarly(page, "webkit");
});

test("WEB-E2E-229 a kept message and one typed on New task before the page was live both stay, in webkit", async ({
  page,
}) => {
  await keptAndTypedEarly(page, "webkit");
});

test("WEB-E2E-229 Back never shows a message to the next person signed in, in webkit", async ({
  page,
}) => {
  await nothingFromTheLastPerson(page, "webkit");
});
