import { openFilesPanel } from "./files-panel";
import { pdfOf } from "./front/files.mjs";
import { createConversation, signIn } from "./session";
import { expect, type Page } from "./test";

// Marking and copying a PDF's text as a person does it, for the PDF specs.

export const LINES = [
  "Rent for November",
  "Paid on 3 November",
  "Total 1,250.00",
] as const;

/** A letter-size page whose three lines stand under each other, as in a report. */
export function report() {
  const content = `BT /F1 14 Tf 20 TL 72 700 Td ${LINES.map((line) => `(${line}) Tj T*`).join(" ")} ET`;
  return pdfOf([
    "<< /Type /Catalog /Pages 2 0 R >>",
    "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
    "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F1 5 0 R >> >> >>",
    `<< /Length ${content.length} >>\nstream\n${content}\nendstream`,
    "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
  ]);
}

export async function open(page: Page, name: RegExp) {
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

/** Drags from the beginning of one text to `past` the end of another, presses Ctrl C and reads the clipboard. */
export async function copied(
  page: Page,
  from: string,
  to: string,
  past: { x: number; y: number },
) {
  // Only Chromium lets a test read the clipboard; elsewhere what is marked is read, which Ctrl C takes.
  const clipboard =
    page.context().browser()?.browserType().name() === "chromium";
  if (clipboard) {
    await page
      .context()
      .grantPermissions(["clipboard-read", "clipboard-write"]);
    await page.evaluate(() => navigator.clipboard.writeText("nothing yet"));
  }
  const text = (words: string) =>
    page.locator(".textLayer").getByText(words, { exact: true });
  await text(to).scrollIntoViewIfNeeded();
  const [start, end] = [
    await text(from).boundingBox(),
    await text(to).boundingBox(),
  ];
  if (!start || !end) throw new Error("The text isn't on the page");
  // A click beside the text first, as a press on marked text would drag it.
  await page.mouse.click(start.x + 120, start.y + 220);
  await page.mouse.move(start.x + 1, start.y + start.height / 2);
  await page.mouse.down();
  await page.mouse.move(end.x + end.width / 2, end.y + end.height / 2, {
    steps: 8,
  });
  await page.mouse.move(
    end.x + end.width + past.x,
    end.y + end.height / 2 + past.y,
    {
      steps: 4,
    },
  );
  await page.mouse.up();
  if (!clipboard) return page.evaluate(() => String(document.getSelection()));
  await page.keyboard.press("ControlOrMeta+C");
  return page.evaluate(() => navigator.clipboard.readText());
}
export const lines = (text: string) =>
  text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean);
