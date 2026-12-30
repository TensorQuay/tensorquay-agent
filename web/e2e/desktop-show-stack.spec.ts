import { randomUUID } from "node:crypto";

import { expect, test } from "@playwright/test";

import { capture } from "./evidence";
import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// WEB-E2E-284 (ADR-0039 §2): "show me the form before you send it". The scripted agent (DESK-U in
// deploy/tests/fixtures/desktop.json) fills in a form in its desktop's browser, looks at the screen, which gets numbers
// for the model, and saves it; its answer names the file by the name the tool gave it.

test.skip(
  process.env.TQA_STACK_SUITE !== "desktop",
  "Requires the desktop stack suite",
);

const PHRASE = "DESK-U show me the form before you send it";
/** The colours of the numbers that are drawn on the picture for the model (computer/marks.rs). */
const MARKS = [
  [200, 30, 30],
  [30, 70, 200],
  [20, 120, 40],
  [150, 30, 150],
];

test("WEB-E2E-284 the agent shows its filled-in form in the answer: plain, whole, the password covered", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 240_000));
  await bootstrap(page);
  const writing = {
    "Idempotency-Key": randomUUID(),
    Origin: baseURL ?? "",
  };
  const created = await page.request.post("/api/v1/conversations", {
    headers: writing,
    data: { title: PHRASE, model_route: "local", template: "desktop" },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  await page.goto(`/c/${id}`);
  const input = page.getByRole("textbox", { name: "Message" });
  await input.fill(PHRASE);
  await input.press("Enter");
  await expect(page.getByText("Shall I send it?")).toBeVisible({
    timeout: afterStart(180_000),
  });

  const shown = page.locator(".shown-frame img[src]");
  await expect(shown).toHaveCount(1);
  await shown.scrollIntoViewIfNeeded();
  // A file of the workspace, in the folder for them, named by its minute; one press opens it large.
  const open = page.getByRole("button", {
    name: /^Open \d{4}-\d{2}-\d{2}-\d{4}\.png: The form, filled in$/,
  });
  const name =
    /Open (\S+\.png):/.exec(
      (await open.getAttribute("aria-label")) ?? "",
    )?.[1] ?? "";
  // The page shows a small copy, whose colours are only near (WEB-U-890): what the agent saved is judged on the file itself.
  expect(
    await shown.evaluate(async (picture: HTMLImageElement) => {
      await picture.decode();
      return picture.naturalWidth / picture.naturalHeight;
    }),
    "the whole screen is shown",
  ).toBeCloseTo(1280 / 800, 2);
  const seen = await page.evaluate(
    async ({ file, marks }) => {
      const answer = await fetch(file);
      if (!answer.ok) throw new Error(`The file answered ${answer.status}`);
      const picture = await createImageBitmap(await answer.blob());
      const { width, height } = picture;
      const context = new OffscreenCanvas(width, height).getContext("2d")!;
      context.drawImage(picture, 0, 0);
      const { data } = context.getImageData(0, 0, width, height);
      const count = ([red, green, blue]: number[]) => {
        let found = 0;
        for (let i = 0; i < data.length; i += 4)
          if (data[i] === red && data[i + 1] === green && data[i + 2] === blue)
            found += 1;
        return found;
      };
      return {
        width,
        height,
        form: count([0, 128, 128]),
        covered: count([96, 96, 96]),
        numbers: marks.map(count),
      };
    },
    {
      file: `/api/v1/conversations/${id}/files/download?path=screenshots/${name}`,
      marks: MARKS,
    },
  );
  console.log(`WEB-E2E-284 ${JSON.stringify(seen)}`);
  expect([seen.width, seen.height]).toEqual([1280, 800]);
  expect(seen.form, "the form is in the picture").toBeGreaterThan(300_000);
  expect(seen.covered, "the password is covered").toBeGreaterThan(5_000);
  expect(Math.max(...seen.numbers), "no numbers in the picture").toBeLessThan(
    50,
  );
  await capture(page, "agent-shows-its-screen");

  const listed = await page.request.get(
    `/api/v1/conversations/${id}/files?path=screenshots`,
  );
  const { items } = (await listed.json()) as { items: { name: string }[] };
  expect(items.map((item) => item.name)).toEqual([name]);
  await open.click();
  const panel = page.getByRole("complementary", { name: "Files" });
  await expect(panel.getByRole("img", { name })).toBeVisible();
  await capture(page, "agent-shows-its-screen-open");
});
