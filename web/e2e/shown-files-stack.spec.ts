import { randomUUID } from "node:crypto";

import { expect, test, type Page } from "@playwright/test";

import { capture } from "./evidence";
import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// WEB-E2E-280: WEB-U-762, 764 and 765 on the real stack: an agent in a real sandbox writes the pictures its answers name.
// The end of a turn and a file's time come from the sandbox's clock; the gateway cuts the file's time to its second, and
// the page's own clock may be wrong.
test.skip(!process.env.TQA_STACK_URL, "Requires the owned files demo stack");

const MONTH = "Open chart.png: Sales by month";
const MAY = "Open chart.png: Sales to May";
const CHANGED = "Open chart.png. Changed since this answer";
const HOUR_MS = 3_600_000;

const drawn = (page: Page) => page.locator(".shown-frame img[src]");
/** Each picture as the browser decoded it: its own width, 0 for one it couldn't draw. */
const widths = (page: Page) =>
  drawn(page).evaluateAll((pictures) =>
    pictures.map((picture) => (picture as HTMLImageElement).naturalWidth),
  );

/** Closes an expanded file and then the panel. */
async function shut(page: Page) {
  const panel = page.getByRole("complementary", { name: "Files" });
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
}

async function say(page: Page, text: string, answer: string, timeout: number) {
  const input = page.getByRole("textbox", { name: "Message" });
  await input.fill(text);
  await input.press("Enter");
  await expect(page.getByText(answer)).toBeVisible({ timeout });
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/, { timeout });
}

test("WEB-E2E-280 an agent's pictures stand in its answers, and an old answer never has a newer one", async ({
  page,
}) => {
  test.setTimeout(budget(1, 210_000));
  await bootstrap(page);
  await page.emulateMedia({ reducedMotion: "reduce" });
  const reads: string[] = [];
  page.on("request", (request) => {
    const url = new URL(request.url());
    if (/\/files\/(content|download)$/.test(url.pathname))
      reads.push(url.search);
  });
  await page.goto("/");
  const ready = afterStart(60_000);
  await say(page, "Draw our sales by month", "March was the weakest", ready);
  await expect(drawn(page)).toHaveCount(1);
  await expect.poll(() => widths(page)).toEqual([640]);
  expect(reads.every((read) => read.includes("if_awake=true"))).toBe(true);
  await capture(page, "shown-files-real-one");

  const chart = page.getByRole("button", { name: MONTH });
  await chart.click();
  const panel = page.getByRole("complementary", { name: "Files" });
  await expect(panel.getByRole("img", { name: "chart.png" })).toBeVisible();
  await capture(page, "shown-files-real-one-open");
  await page.keyboard.press("Escape");
  await page.keyboard.press("Escape");
  await expect(panel).toBeHidden();
  await expect(chart).toBeFocused();

  // A person asks again; the same file is drawn anew.
  await page.waitForTimeout(1_100);
  await say(page, "And with April and May?", "May is the best month", ready);
  await expect(page.getByRole("button", { name: MAY })).toBeVisible();
  await expect(page.getByRole("button", { name: CHANGED })).toBeVisible();
  await expect.poll(() => widths(page)).toEqual([640]);
  await capture(page, "shown-files-real-changed");

  // The same on a page opened anew, whatever time the person's computer has.
  for (const wrong of [0, -HOUR_MS, HOUR_MS]) {
    await page.clock.setFixedTime(new Date(Date.now() + wrong));
    await page.reload();
    await expect(page.getByRole("button", { name: CHANGED })).toBeVisible();
    await expect(page.getByRole("button", { name: MAY })).toBeVisible();
    await expect.poll(() => widths(page)).toEqual([640]);
  }

  const photos = "Now the photos for the page, please.";
  await say(page, photos, "Three that fit the page", ready);
  await expect(page.getByText("Not in the workspace now")).toBeVisible();
  await expect.poll(() => widths(page)).toEqual([640, 640, 640, 640]);
  await expect(page.getByRole("button", { name: /draft/ })).toHaveCount(0);
  await capture(page, "shown-files-real-photos");
  await page.setViewportSize({ width: 390, height: 844 });
  await capture(page, "shown-files-real-photos-390");

  // A PDF and a web page are cards; each opens as what it is, on a laptop and on a phone.
  await say(page, "As a report and a page too?", "The same as a report", ready);
  for (const width of [1280, 390]) {
    await page.setViewportSize({ width, height: 844 });
    await capture(page, `shown-files-real-cards-${width}`);
    await page.getByRole("button", { name: MAY }).click();
    await expect(panel.getByRole("img", { name: "chart.png" })).toBeVisible();
    await capture(page, `shown-files-real-chart-${width}`);
    await shut(page);
    await page.getByRole("button", { name: /^Open report\.pdf/ }).click();
    await expect(panel.getByText("Sales, January to May")).toBeVisible();
    await capture(page, `shown-files-real-pdf-${width}`);
    await shut(page);
    await page.getByRole("button", { name: /^Open index\.html/ }).click();
    const site = panel.frameLocator("iframe");
    await expect(site.getByText("May 740")).toBeVisible();
    await expect(site.getByText("May 740")).toHaveCSS(
      "background-color",
      "rgb(43, 92, 153)",
    );
    await capture(page, `shown-files-real-page-${width}`);
    await shut(page);
  }
});

// Where the files of a sleeping task are read: a microVM's workspace is a disk that only its sandbox opens, so nothing of
// it may be read by the page itself; on Docker it is a folder of the server's.
test("WEB-E2E-285 an old task's pictures start no sandbox until one is pressed", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 180_000));
  const asleep = process.env.TQA_STACK_BACKEND === "firecracker";
  await bootstrap(page);
  await page.goto("/");
  const ready = afterStart(60_000);
  await say(page, "Three pictures for the wall", "Three for the wall", ready);
  await expect.poll(() => widths(page)).toEqual([640, 640, 640]);
  const id = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  const running = async () => {
    const listed = await page.request.get("/api/v1/admin/sandboxes");
    const { items } = (await listed.json()) as {
      items: { conversation_id: string }[];
    };
    return items.filter((item) => item.conversation_id === id).length;
  };
  const stop = async () => {
    const stopped = await page.request.post(
      `/api/v1/admin/sandboxes/${id}/stop`,
      {
        headers: {
          "Idempotency-Key": randomUUID(),
          Origin: baseURL ?? "",
        },
        data: {},
      },
    );
    expect(stopped.ok(), await stopped.text()).toBe(true);
    await expect.poll(running, { timeout: 60_000 }).toBe(0);
  };
  expect(await running()).toBe(1);
  await stop();

  // Opened again, and left alone for a while.
  await page.reload();
  const cards = page.getByRole("button", {
    name: /^Open \w+\.png\. Press to open$/,
  });
  if (asleep) await expect(cards).toHaveCount(3);
  else await expect.poll(() => widths(page)).toEqual([640, 640, 640]);
  await page.waitForTimeout(8_000);
  expect(await running(), "opening the page starts nothing").toBe(0);
  await capture(page, `shown-files-old-task-${asleep ? "microvm" : "docker"}`);
  if (!asleep) return;

  await cards.first().click();
  await expect.poll(running, { timeout: 60_000 }).toBe(1);
  const panel = page.getByRole("complementary", { name: "Files" });
  await expect(panel.getByRole("img", { name: "spring.png" })).toBeVisible({
    timeout: ready,
  });
  await capture(page, "shown-files-old-task-pressed");

  // The control: the same read without the page's word for "only while it is awake" does start one.
  await stop();
  const read = await page.request.get(
    `/api/v1/conversations/${id}/files/content?path=wall/spring.png`,
    { timeout: 120_000 },
  );
  expect([200, 409]).toContain(read.status());
  await expect.poll(running, { timeout: 60_000 }).toBe(1);
});
