import { capture } from "./evidence";
import { openFilesPanel } from "./files-panel";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-236 (backs WEB-U-744, 18.6.1): a task page left open over an upgrade. The new version no longer has the code
// files the page asks for, so its Files panel can't open; after one more try the page offers its own reload, and the
// message being written is still there after it.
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
    await panel.getByRole("button", { name: "Try again" }).click();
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
