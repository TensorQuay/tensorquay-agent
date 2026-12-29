import { openFilesPanel } from "./files-panel";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-369: the guide says that a PDF's text can be selected and copied. With the mouse and Ctrl C, as a person does
// it: over two pages, and in Chinese; what lands on the clipboard is the text.

async function open(page: Page, name: RegExp) {
  await signIn(page);
  await page.goto(await createConversation(page));
  const panel = await openFilesPanel(page);
  await panel.getByRole("button", { name: "reports" }).click();
  await panel.getByRole("button", { name }).click();
  await expect(
    panel.getByRole("group", { name: "Page 1" }).locator(".textLayer"),
  ).not.toBeEmpty();
  return panel;
}

/** Drags from the beginning of one text to the end of another, presses Ctrl C and reads the clipboard. */
async function copied(page: Page, from: string, to: string) {
  await page.context().grantPermissions(["clipboard-read", "clipboard-write"]);
  await page.evaluate(() => navigator.clipboard.writeText("nothing yet"));
  const text = (words: string) =>
    page.locator(".textLayer").getByText(words, { exact: true });
  await text(to).scrollIntoViewIfNeeded();
  const [start, end] = [
    await text(from).boundingBox(),
    await text(to).boundingBox(),
  ];
  if (!start || !end) throw new Error("The text isn't on the page");
  await page.mouse.move(start.x + 1, start.y + start.height / 2);
  await page.mouse.down();
  await page.mouse.move(end.x + end.width / 2, end.y + end.height / 2, {
    steps: 8,
  });
  await page.mouse.move(end.x + end.width + 1, end.y + end.height / 2, {
    steps: 4,
  });
  await page.mouse.up();
  await page.keyboard.press("ControlOrMeta+C");
  return page.evaluate(() => navigator.clipboard.readText());
}
const lines = (text: string) =>
  text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);

test("WEB-E2E-369 a PDF's text copied over two pages, and in Chinese", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 1800 });
  const panel = await open(page, /^long\.pdf/);
  await panel.getByRole("group", { name: "Page 2" }).scrollIntoViewIfNeeded();
  expect(
    lines(
      await copied(
        page,
        "Page 1 of the long brief",
        "Page 2 of the long brief",
      ),
    ),
  ).toEqual(["Page 1 of the long brief", "Page 2 of the long brief"]);
  await open(page, /^chinese\.pdf/);
  expect(await copied(page, "中文報告", "中文報告")).toBe("中文報告");
});
