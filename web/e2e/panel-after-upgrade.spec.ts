import { capture } from "./evidence";
import { openFilesPanel } from "./files-panel";
import { SLOW_RUN } from "./front/slow-run.mjs";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-236 (backs WEB-U-744, 18.6.1): a task page left open over an upgrade. The new version no longer has the code
// files the page asks for, so its Files panel can't open; the page offers its own reload at once, and the message being
// written is still there after it.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-236 a panel whose code is gone offers the reload (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    await page.goto(await createConversation(page));
    const box = page.getByLabel("Message", { exact: true });
    await box.fill("Ask the warehouse about the oak table");
    await page.waitForLoadState("networkidle");
    // The upgraded server answers 404 for every file of the version before.
    await page.route(/\/_next\/static\/chunks\//, (route) =>
      route.fulfill({ status: 404, body: "" }),
    );
    await page.getByRole("button", { name: "Files", exact: true }).click();
    const panel = page.getByRole("complementary", { name: "Files" });
    await expect(panel.getByRole("alert")).toHaveText(
      "This panel could not be displayed.",
    );
    const reload = panel.getByRole("button", { name: "Reload the page" });
    await expect(reload).toBeVisible();
    await capture(page, `panel-after-upgrade-${width}`);

    await page.unroute(/\/_next\/static\/chunks\//);
    await reload.click();
    await expect(box).toHaveValue("Ask the warehouse about the oak table");
    // A wide screen remembers that the panel was open.
    await openFilesPanel(page);
    await expect(
      panel.getByRole("tablist", { name: "Task views" }),
    ).toBeVisible();
    await expect(panel.getByRole("alert")).toHaveCount(0);
  });

// Found on 28 Dec 2026 on a real upgrade, 18.6.4 to the next: the task worked on and ended well, but its open page had
// never drawn an answer, and the code for it was gone: a failure stood where the whole conversation had been.
test("WEB-E2E-236 a task that works over the upgrade still shows its answer", async ({
  page,
  baseURL,
}) => {
  if (!baseURL) throw new Error("The configuration must supply the origin");
  await page
    .context()
    .addCookies([{ name: "fixture_hold", value: "steps", url: baseURL }]);
  await signIn(page);
  await page.goto(await createConversation(page));
  const box = page.getByLabel("Message", { exact: true });
  await box.fill(SLOW_RUN);
  await box.press("Enter");
  // The run waits while its model thinks: not a word of the answer has come.
  await expect(page.getByRole("button", { name: /^Thinking…/ })).toBeVisible();
  await page.waitForTimeout(1000);
  await page.route(/\/_next\/static\/chunks\//, (route) =>
    route.fulfill({ status: 404, body: "" }),
  );
  const task = new URL(page.url()).pathname.split("/").at(-1);
  const done = page.getByLabel("Run status").filter({ hasText: /^Done/ });
  await expect
    .poll(
      async () => {
        await page.request.post(`/api/v1/conversations/${task}/fixture-resume`);
        return done.count();
      },
      { timeout: 45_000 },
    )
    .toBe(1);
  await expect(
    page.getByText("This panel could not be displayed."),
  ).toHaveCount(0);
  await expect(
    page.getByRole("article", { name: "Your message" }),
  ).toContainText(SLOW_RUN);
  await expect(page.getByText(/to check it again\./)).toBeVisible();
  await capture(page, "answer-after-upgrade");
});
