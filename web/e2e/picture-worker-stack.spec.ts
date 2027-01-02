import { expect, test } from "@playwright/test";

import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// WEB-E2E-385 (backs WEB-U-890): on a real installation, whose own security policy says what may run, a picture's small
// copy is made by the page's worker. A worker that is refused shows on nothing: the picture then stands there from its
// own bytes, and a long task's page holds them all.
test.skip(!process.env.TQA_STACK_URL, "Requires the owned files demo stack");

type Seen = { started: string[]; made: (string | null)[]; failed: number };

test("WEB-E2E-385 a sent picture's small copy is made by the page's worker, and the console is clean", async ({
  page,
}) => {
  test.setTimeout(budget(1, 150_000));
  await page.addInitScript(() => {
    const seen: Seen = { started: [], made: [], failed: 0 };
    const Real = window.Worker;
    window.Worker = class extends Real {
      constructor(url: string | URL, options?: WorkerOptions) {
        super(url, options);
        seen.started.push(String(url));
        this.addEventListener("error", () => (seen.failed += 1));
        this.addEventListener(
          "message",
          ({ data }: MessageEvent<{ copy?: Blob | null }>) => {
            seen.made.push(
              data.copy ? `${data.copy.type} ${data.copy.size}` : null,
            );
          },
        );
      }
    };
    Object.assign(window, { seenWorkers: seen });
  });
  await bootstrap(page);
  await page.goto("/");
  const said: string[] = [];
  page.on("pageerror", (error) => said.push(error.message));
  page.on("console", (line) => {
    if (line.type() === "error" || line.type() === "warning")
      said.push(line.text());
  });
  // A megabyte, most of it a band that doesn't press together, as a photo.
  const photo = await page.evaluate(() => {
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = [1280, 800];
    const pen = canvas.getContext("2d")!;
    pen.fillStyle = "#f4f5f7";
    pen.fillRect(0, 0, 1280, 800);
    const band = pen.createImageData(1280, 256);
    for (let at = 0; at < band.data.length; at += 65_536)
      crypto.getRandomValues(band.data.subarray(at, at + 65_536));
    for (let at = 3; at < band.data.length; at += 4) band.data[at] = 255;
    pen.putImageData(band, 0, 0);
    return canvas.toDataURL("image/png").split(",")[1] ?? "";
  });
  const buffer = Buffer.from(photo, "base64");
  expect(buffer.length).toBeGreaterThan(900_000);
  await page
    .getByLabel("Choose files to attach")
    .setInputFiles({ name: "harbour.png", mimeType: "image/png", buffer });
  await expect(page.getByText("harbour.png").first()).toBeVisible();
  await page
    .getByRole("textbox", { name: "Message" })
    .fill("Write a page by its full path");
  const send = page.getByRole("button", { name: "Send" });
  await expect(send).toBeEnabled({ timeout: afterStart(60_000) });
  await send.click();
  const sent = page.getByRole("img", { name: "harbour.png" });
  await expect(sent).toBeVisible({ timeout: afterStart(60_000) });
  await expect
    .poll(() =>
      sent.evaluate((picture: HTMLImageElement) => picture.naturalWidth),
    )
    .toBeGreaterThan(0);

  const seen = await page.evaluate(
    () => (window as unknown as { seenWorkers: Seen }).seenWorkers,
  );
  console.log(
    `WEB-E2E-385 ${JSON.stringify({ ...seen, given: buffer.length, said })}`,
  );
  expect(seen.failed, "the worker is refused").toBe(0);
  expect(seen.started).toHaveLength(1);
  expect(seen.made).toHaveLength(1);
  expect(seen.made[0], "the worker made a copy").toMatch(/^image\//);
  expect(
    await sent.evaluate((picture: HTMLImageElement) => picture.naturalWidth),
    "the page shows the copy, not the picture's own bytes",
  ).toBe(1080);
  expect(said, "the browser's console").toEqual([]);
});
