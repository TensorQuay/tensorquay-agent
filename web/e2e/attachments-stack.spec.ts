import { createHash } from "node:crypto";
import { createReadStream } from "node:fs";
import { mkdir, readFile, rename, rm, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Page } from "@playwright/test";

import { box, done, mine, MICROVM, say, task, writing } from "./everyday";
import { openFilesPanel } from "./files-panel";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// Files from the person's side on the real stack. The scripted model answers by the phrase in a task's first message
// (deploy/tests/fixtures/attachments.json) and quotes what its request carried; the stack's upload space is 30 MiB and
// its download limit 400 MiB (deploy/tests/demo_attachments.py).
test.skip(
  process.env.TQA_STACK_SUITE !== "attachments",
  "Requires the attachments stack suite",
);

const MIB = 1024 * 1024;
const form = (page: Page) =>
  page.getByRole("form", { name: "Message composer" });
const chips = (page: Page) =>
  form(page).getByRole("list", { name: "Attached files" });
type Attached = { name: string; mimeType: string; buffer: Buffer };
const attach = (page: Page, files: Attached[]) =>
  page.getByLabel("Choose files to attach").setInputFiles(files);
const blob = (name: string, bytes: number, fill = 7): Attached => ({
  name,
  mimeType: "application/octet-stream",
  buffer: Buffer.alloc(bytes, fill),
});
/** Sends once every upload has ended. */
async function send(page: Page, text: string) {
  await expect(box(page)).toBeEnabled();
  await box(page).fill(text);
  const button = form(page).getByRole("button", { name: "Send", exact: true });
  await expect(button).toBeEnabled({ timeout: scaled(120_000) });
  await button.click();
}
async function picture(page: Page, name: string) {
  const folder = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!folder) return;
  await mkdir(folder, { recursive: true });
  await page.screenshot({ path: join(folder, `attachments-${name}.png`) });
}
const sum = (bytes: Buffer) => createHash("sha256").update(bytes).digest("hex");

/** Stops and starts the whole installation, by the driver (demo_tasks.Hands). */
async function restart() {
  const folder = process.env.TQA_TASKS_MARKERS;
  if (!folder) throw new Error("The driver must supply TQA_TASKS_MARKERS");
  const answer = join(folder, "answer");
  await rm(answer, { force: true });
  await writeFile(join(folder, "ask.partial"), '{"do":"restart"}');
  await rename(join(folder, "ask.partial"), join(folder, "ask"));
  const read = () => readFile(answer, "utf8").catch(() => null);
  await expect.poll(read, { timeout: scaled(300_000) }).not.toBeNull();
  const said = JSON.parse((await read()) ?? "{}") as { failed?: string };
  if (said.failed) throw new Error(`The restart failed: ${said.failed}`);
}

test("WEB-E2E-321 thirty-two files at once, one of exactly 25 MiB, arrive whole, and a thirty-third is said", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "Many files");
  const files = [
    blob("film.bin", 25 * MIB),
    ...Array.from({ length: 31 }, (_, index) =>
      blob(
        `note-${String(index + 1).padStart(2, "0")}.txt`,
        100,
        65 + (index % 26),
      ),
    ),
  ];
  await attach(page, [...files, blob("one-too-many.txt", 10)]);
  await expect(
    page.getByText("1 file was not added: up to 32 per message"),
  ).toBeVisible();
  await expect(chips(page).getByRole("listitem")).toHaveCount(32);
  await picture(page, "321-attached");
  await send(page, "Count what I attached.");
  await expect(page.getByText("I counted them.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);
  // The agent has them all, and what the person can take back is what they sent.
  const events = await page.request.get(
    `/api/v1/conversations/${id}/events?limit=1000`,
  );
  expect(await events.text()).toContain(
    `32 files, ${String(25 * MIB + 31 * 100)} bytes`,
  );
  for (const { name, buffer } of files) {
    const got = await page.request.get(
      `/api/v1/conversations/${id}/files/download?path=uploads/${name}`,
    );
    expect(got.status(), name).toBe(200);
    expect(sum(await got.body()), name).toBe(sum(buffer));
  }
});

/** A small valid picture: one point. */
const POINT = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
  "base64",
);
for (const [route, parts] of [
  ["sees", "image_url, image_url, image_url, image_url, then none."],
  ["local", "none, none, none, none, then none."],
] as const)
  test(`WEB-E2E-322 five pictures attached on the page: the model "${route}" gets ${route === "sees" ? "the first four" : "their paths only"}`, async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(budget(1, 180_000));
    if (!baseURL) throw new Error("The driver must supply the stack origin");
    await signedIn(page);
    await task(page, baseURL, `Pictures to ${route}`, route);
    const names = [1, 2, 3, 4, 5].map((n) => `picture-${String(n)}.png`);
    await attach(
      page,
      names.map((name) => ({ name, mimeType: "image/png", buffer: POINT })),
    );
    await send(page, "Look at my pictures.");
    await expect(page.getByText(`Parts: ${parts}`)).toBeVisible({
      timeout: afterStart(120_000),
    });
    await done(page);
    // Under the message each shows as its picture, not as a broken one.
    const shown = mine(page).getByRole("img");
    await expect(shown).toHaveCount(5);
    await expect
      .poll(() =>
        shown.evaluateAll((all) =>
          all.every((each) => (each as HTMLImageElement).naturalWidth > 0),
        ),
      )
      .toBe(true);
    await picture(page, `322-${route}`);
  });

/** A fifth of a second of silence, as WAV: 8 kHz, 16 bits, one channel. */
function silence(): Buffer {
  const data = Buffer.alloc(3200);
  const head = Buffer.alloc(44);
  head.write("RIFF", 0);
  head.writeUInt32LE(36 + data.length, 4);
  head.write("WAVEfmt ", 8);
  head.writeUInt32LE(16, 16);
  head.writeUInt16LE(1, 20);
  head.writeUInt16LE(1, 22);
  head.writeUInt32LE(8000, 24);
  head.writeUInt32LE(16_000, 28);
  head.writeUInt16LE(2, 32);
  head.writeUInt16LE(16, 34);
  head.write("data", 36);
  head.writeUInt32LE(data.length, 40);
  return Buffer.concat([head, data]);
}
test("WEB-E2E-323 a sound goes to the model that hears; one that doesn't is said before it is sent", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const voice = {
    name: "voice.wav",
    mimeType: "audio/wav",
    buffer: silence(),
  };
  const deaf = form(page).getByText(/isn't set to hear sound\./);
  await task(page, baseURL, "A sound to one that hears", "hears");
  await attach(page, [voice]);
  await expect(chips(page).getByText("voice.wav")).toBeVisible();
  await send(page, "Listen to my message.");
  await expect(page.getByText("Sound: wav.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);
  await expect(deaf).toHaveCount(0);

  await task(page, baseURL, "A sound to one that doesn't");
  await attach(page, [voice]);
  await expect(deaf).toBeVisible();
  await expect(
    form(page).getByText("Choose a model that hears it: Model that hears."),
  ).toBeVisible();
  await picture(page, "323-deaf");
  await send(page, "Listen to my message.");
  await expect(page.getByText("Sound: none.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);
});

test("WEB-E2E-324 the upload space is full: the file says so, and there is room once the agent has deleted one", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "A full upload space");
  await attach(page, [blob("old.bin", 20 * MIB)]);
  await send(page, "Keep these files for me.");
  await expect(page.getByText("I keep them.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);

  const fresh = blob("new.bin", 15 * MIB, 9);
  await attach(page, [fresh]);
  await expect(
    form(page).getByText("The workspace upload space is full"),
  ).toBeVisible({ timeout: scaled(120_000) });
  await picture(page, "324-full");
  await form(page).getByRole("button", { name: "Remove new.bin" }).click();
  await expect(chips(page)).toHaveCount(0);
  await say(page, "Delete old.bin, please.");
  await expect(page.getByText("I deleted old.bin.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);

  await attach(page, [fresh]);
  await send(page, "Take the new one.");
  await expect(page.getByText("The new file is here.")).toBeVisible({
    timeout: afterStart(60_000),
  });
  await done(page);
  await expect(mine(page).last()).toContainText("new.bin");
});

test("WEB-E2E-325 a file of 300 MB the agent made is downloaded from the panel, every byte", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 420_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const id = await task(page, baseURL, "A large file");
  await say(page, "Make a large file.");
  await expect(page.getByText("The large file is ready.")).toBeVisible({
    timeout: afterStart(180_000),
  });
  await done(page);
  const events = await page.request.get(
    `/api/v1/conversations/${id}/events?limit=1000`,
  );
  const made = /([0-9a-f]{64}) {2}film\.bin/.exec(await events.text())?.[1];
  expect(made).toBeDefined();
  const panel = await openFilesPanel(page);
  await panel.getByRole("button", { name: "Refresh files" }).click();
  await panel.getByRole("button", { name: /^film\.bin/ }).click();
  const file = panel.getByRole("region", { name: "film.bin" });
  const link = file.getByRole("link", { name: "Download" });
  await expect(link).toBeVisible();
  await picture(page, "325-panel");
  const [download] = await Promise.all([
    page.waitForEvent("download"),
    link.click(),
  ]);
  expect(download.suggestedFilename()).toBe("film.bin");
  // Read in pieces: the file is larger than this program should hold at once.
  const got = createHash("sha256");
  let bytes = 0;
  for await (const piece of createReadStream(await download.path())) {
    got.update(piece as Buffer);
    bytes += (piece as Buffer).length;
  }
  expect(bytes).toBe(300_000_000);
  expect(got.digest("hex")).toBe(made);
  await download.delete();
});

/** A site the agent made, open in the panel, then `away`, then a link in it. */
async function previewAfter(
  page: Page,
  baseURL: string,
  name: string,
  away: () => Promise<void>,
) {
  await signedIn(page);
  await task(page, baseURL, `A site, ${name}`);
  await say(page, "Make a small site.");
  await expect(page.getByText("The site is ready.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await done(page);
  const panel = await openFilesPanel(page);
  await panel.getByRole("button", { name: "Refresh files" }).click();
  await panel.getByRole("button", { name: "shop", exact: true }).click();
  await panel.getByRole("button", { name: /^index\.html/ }).click();
  const site = panel
    .getByRole("region", { name: "index.html" })
    .frameLocator("iframe");
  await expect(site.getByRole("heading", { name: "Our shop" })).toBeVisible();
  await away();
  await picture(page, `326-${name}-before`);
  // The server has forgotten the preview's address, so this link can't open: the preview takes a new address by itself
  // and is back at the page chosen first, never left at the server's error.
  const forgotten = await page.locator("iframe.file-page").getAttribute("src");
  await site.getByRole("link", { name: "Prices" }).click();
  await expect(page.locator("iframe.file-page")).not.toHaveAttribute(
    "src",
    forgotten ?? "",
    { timeout: scaled(20_000) },
  );
  await expect(site.getByRole("heading", { name: "Our shop" })).toBeVisible();
  await site.getByRole("link", { name: "Prices" }).click();
  const wanted = site.getByRole("heading", { name: "Chair 120" });
  // Its picture shows what the person sees when the link doesn't open.
  await wanted
    .waitFor({ timeout: scaled(20_000) })
    .finally(() => picture(page, `326-${name}-after`));
}
test("WEB-E2E-326 a link in an open preview opens after the installation was restarted", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 420_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await previewAfter(page, baseURL, "restart", async () => {
    await restart();
    await expect(page.getByText("Reconnecting to the task…")).toHaveCount(0, {
      timeout: afterStart(120_000),
    });
  });
});
test("WEB-E2E-326 a link in an open preview opens after more than 15 minutes", async ({
  page,
  baseURL,
}) => {
  test.skip(
    process.env.TQA_STACK_LONG !== "1",
    "Waits 16 minutes: TQA_STACK_LONG=1",
  );
  test.setTimeout(budget(1, 1_320_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await previewAfter(page, baseURL, "long", () => page.waitForTimeout(960_000));
});

test("WEB-E2E-327 a PDF asked for on the Workstation opens in the panel", async ({
  page,
  baseURL,
}) => {
  test.skip(MICROVM, "The microVM installation offers Minimal alone");
  test.setTimeout(budget(1, 240_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const made = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: {
      title: "An offer as PDF",
      model_route: "local",
      template: "workstation",
    },
  });
  expect(made.status()).toBe(201);
  const { id } = (await made.json()) as { id: string };
  await page.goto(`/c/${id}`);
  await say(page, "Print the offer as a PDF.");
  await expect(page.getByText("The offer is in offer.pdf.")).toBeVisible({
    timeout: afterStart(180_000),
  });
  await done(page);
  const panel = await openFilesPanel(page);
  await panel.getByRole("button", { name: "Refresh files" }).click();
  await panel.getByRole("button", { name: /^offer\.pdf/ }).click();
  const drawn = panel
    .getByRole("region", { name: "offer.pdf" })
    .getByRole("group", { name: "Page 1" })
    .locator("canvas");
  await expect(drawn).toBeVisible({ timeout: scaled(30_000) });
  // Drawn, not blank: the page has dark points where its text is.
  await expect
    .poll(() =>
      drawn.evaluate((element) => {
        const canvas = element as HTMLCanvasElement;
        const points = canvas
          .getContext("2d")
          ?.getImageData(0, 0, canvas.width, canvas.height).data;
        let dark = 0;
        for (let at = 0; points && at < points.length; at += 4)
          if ((points[at] ?? 255) < 100 && (points[at + 3] ?? 0) > 200) dark++;
        return dark;
      }),
    )
    .toBeGreaterThan(50);
  await picture(page, "327-pdf");
});
