import { capture } from "./evidence";
import { openFilesPanel } from "./files-panel";
import { settled } from "./motion";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-243 (backs WEB-U-748 and WEB-U-500, 18.6.3): the lines that name refused sites and files at the server's root
// come while a person looks at the page. They must not push the page down, and must be seen without scrolling. The fake
// front serves no site: the pass and the page, with two reports of its own after it has drawn, are this test's; the
// gateway's reporter itself runs in WEB-E2E-032.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-243 the lines of a page's reports move nothing of it, and are seen (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    await page.goto(await createConversation(page));
    await page.route(/\/api\/v1\/conversations\/[^/]+\/site$/, (route) => {
      const site = new URL(route.request().url()).pathname;
      return route.fulfill({
        status: 201,
        json: {
          pass: "p4ss",
          folder: "reports",
          url: `${site}/p4ss/reports/`,
          expires_in_seconds: 900,
          network: { any: false, hosts: [] },
        },
      });
    });
    await page.route(/\/site\/p4ss\/reports\//, (route) =>
      route.fulfill({
        contentType: "text/html",
        body: `<!doctype html><h1>Report</h1><script>
          const say = (kind, paths, more, after) => setTimeout(() =>
            parent.postMessage({ type: "tqa-site-report", kind, paths, more }, "*"), after);
          say("blocked", ["fonts.example.org"], 0, 1500);
          say("root", ["/assets/index.css", "/assets/index.js", "/favicon.svg"], 4, 3500);
        </script>`,
      }),
    );
    const panel = await openFilesPanel(page);
    await panel.getByRole("button", { name: /^reports/ }).click();
    await panel.getByRole("button", { name: /^report\.html/ }).click();
    const frame = panel.getByTitle("Preview of report.html");
    await expect(
      panel.frameLocator("iframe").getByRole("heading", { name: "Report" }),
    ).toBeVisible();
    await settled(page);
    const refused = panel.getByText(
      "Blocked by the network setting: fonts.example.org",
      { exact: true },
    );
    const root = panel.getByText(
      /^This page asks for files at the server's root/,
    );
    await expect(refused).toHaveCount(0);
    const before = await frame.boundingBox();
    for (const line of [refused, root]) {
      await expect(line).toBeVisible();
      await settled(page);
      expect((await frame.boundingBox())?.y).toBe(before?.y);
    }
    await capture(page, `site-lines-${width}`);
    // Whole on the screen as they come, with nothing scrolled: the frame gives them their room.
    for (const line of [refused, root])
      await expect(line).toBeInViewport({ ratio: 1 });
  });
