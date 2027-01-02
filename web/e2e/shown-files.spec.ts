import { randomBytes, randomUUID } from "node:crypto";
import { crc32, deflateSync } from "node:zlib";

import type { Page } from "@playwright/test";

import { axeViolations, tabWalk } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, resetFront, test } from "./test";

/*
 * WEB-E2E-249 to 251 and 272 to 274: the agent's answer shows the task's files. The test front answers "Show files" with the Markdown that follows; the files themselves are the spec's own.
 */
const WIDTHS = [
  [1440, 900],
  [1280, 800],
  [390, 844],
] as const;

type Kept = {
  at?: string;
  asleep?: boolean;
  wide?: boolean;
  /** The gateway refuses it to this person. */
  refused?: boolean;
  /** Its bytes; a drawing without them. */
  body?: Buffer;
  /** The only task whose workspace has it; any task's without one. */
  task?: string;
};
const LONG_AGO = "2026-01-01T00:00:00Z";
const LATER = "2099-01-01T00:00:00Z";

/** A real picture, 480 x 360 or, `wide`, 1280 x 400, as an SVG that would run a script if it were a document. */
const drawing = (wide = false) => {
  const [width, height] = wide ? [1280, 400] : [480, 360];
  return `<svg xmlns="http://www.w3.org/2000/svg" width="${width}" height="${height}"><rect width="100%" height="100%" fill="#cfe0f5"/><rect x="40" y="120" width="80" height="200" fill="#2f6db3"/><rect x="200" y="60" width="80" height="260" fill="#2f6db3"/><script>top.document.title="ran"</script></svg>`;
};

/** Answers the workspace's file reads from `files`, and writes each down. */
async function keep(page: Page, files: Record<string, Kept>) {
  const reads: { path: string; quiet: boolean; bytes: boolean }[] = [];
  await page.route(/\/files\/(content|download)\?/, (route) => {
    const url = new URL(route.request().url());
    const path = url.searchParams.get("path") ?? "";
    const quiet = url.searchParams.get("if_awake") === "true";
    const bytes = url.pathname.endsWith("/download");
    reads.push({ path, quiet, bytes });
    const file = files[path];
    const refuse = (status: number, code: string) =>
      route.fulfill({
        status,
        json: { error: { code, message: "private", retryable: false } },
      });
    if (!file || (file.task && !url.pathname.includes(file.task)))
      return refuse(404, "not_found");
    if (file.refused) return refuse(403, "forbidden");
    if (file.asleep && quiet) return refuse(409, "sandbox_not_ready");
    if (file.asleep) file.asleep = false;
    const body = file.body ?? drawing(file.wide);
    return bytes
      ? route.fulfill({ contentType: "application/octet-stream", body })
      : route.fulfill({
          json: {
            path,
            size: body.length,
            modified_at: file.at ?? LONG_AGO,
            etag: `"${path}-${file.at ?? LONG_AGO}"`,
            binary: true,
            truncated: false,
            text: null,
          },
        });
  });
  return reads;
}

/** A task whose agent answers with `markdown`, once its run has ended. */
async function answered(page: Page, markdown: string, task?: string) {
  const path = task ?? (await createConversation(page));
  const sent = await page.request.post(
    `/api/v1/conversations/${path.split("/").at(-1) ?? ""}/messages`,
    {
      headers: { "Idempotency-Key": randomUUID() },
      data: { text: `Show files\n${markdown}`, attachments: [] },
    },
  );
  expect(sent.status()).toBe(202);
  await page.goto(path);
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
    timeout: 20_000,
  });
  return path;
}
const sideways = (page: Page) =>
  page.evaluate(() => document.documentElement.scrollWidth - window.innerWidth);
const idOf = (task: string) => task.split("/").at(-1) ?? "";
const drawn = (page: Page) => page.locator(".shown-frame img[src]");

for (const [width, height] of WIDTHS) {
  test(`WEB-E2E-249 one chart: shown, opened, and back to it (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    const reads = await keep(page, { "chart.svg": {} });
    await answered(
      page,
      "March was the weakest month.\n\n![Sales by month](chart.svg)\n\nThe numbers come from sales.csv.",
    );
    const chart = page.getByRole("button", {
      name: "Open chart.svg: Sales by month",
    });
    await expect(drawn(page)).toHaveCount(1);
    const frame = await page.locator(".shown-frame").boundingBox();
    // One picture alone is 360 px wide, or as wide as the talk; a frame of 4 to 3 either way.
    expect(frame?.width).toBeLessThanOrEqual(360);
    if (width > 400) expect(Math.round(frame?.width ?? 0)).toBe(360);
    expect((frame?.width ?? 0) / (frame?.height ?? 1)).toBeCloseTo(4 / 3, 1);
    expect(await sideways(page)).toBeLessThanOrEqual(0);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `shown-files-one-${width}`);
    // What the page read by itself: the size and the bytes, never in a way that wakes a sandbox.
    expect(
      reads.every(({ path, quiet }) => path === "chart.svg" && quiet),
    ).toBe(true);
    expect(reads.filter(({ bytes }) => bytes)).toHaveLength(1);

    await chart.click();
    const panel = page.getByRole("complementary", { name: "Files" });
    await expect(panel.getByRole("img", { name: "chart.svg" })).toBeVisible();
    // Beside the talk it opens wide at once; over it, on a phone, there is one width.
    if (width > 400) await expect(panel).toHaveAttribute("data-split", "split");
    // The narrower talk beside it makes the picture no larger than it was.
    if (width > 400)
      expect(
        (await page.locator(".shown-frame").boundingBox())?.width,
      ).toBeLessThanOrEqual(360);
    await capture(page, `shown-files-one-open-${width}`);
    // Escape steps back from wide to the panel, and from the panel to the talk.
    await page.keyboard.press("Escape");
    if (width > 400) await page.keyboard.press("Escape");
    await expect(panel).toBeHidden();
    await expect(chart).toBeFocused();
    expect(await page.title()).not.toBe("ran");
  });

  test(`WEB-E2E-249 three pictures, a report and a table (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await keep(page, {
      "harbour.svg": {},
      "market.svg": { wide: true },
      "hill.svg": {},
      "report.pdf": {},
      "budget.xlsx": {},
    });
    await answered(
      page,
      "![The harbour](harbour.svg)\n![The market square](market.svg)\n![The hill](hill.svg)\n\nBoth are ready:\n\n- [Report](report.pdf)\n- [Budget](budget.xlsx)\n\nPage 1 of [the report](report.pdf) is enough.",
    );
    await expect(drawn(page)).toHaveCount(3);
    const tops = await page
      .locator(".shown-frame")
      .evaluateAll((all) =>
        all.map((one) => Math.round(one.getBoundingClientRect().top)),
      );
    // Side by side where the talk is wide, two in a row on a phone.
    expect(new Set(tops).size).toBe(width > 400 ? 1 : 2);
    await expect(
      page.getByRole("button", { name: /^Open report\.pdf\. PDF · / }),
    ).toBeVisible();
    await expect(
      page.getByRole("button", { name: /^Open budget\.xlsx\. Spreadsheet · / }),
    ).toBeVisible();
    await expect(page.getByRole("button", { name: "the report" })).toHaveCSS(
      "text-decoration-line",
      "underline",
    );
    expect(await sideways(page)).toBeLessThanOrEqual(0);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `shown-files-many-${width}`);
    // Each opens its own file.
    await page.getByRole("button", { name: "Open hill.svg: The hill" }).click();
    await expect(
      page
        .getByRole("complementary", { name: "Files" })
        .getByRole("img", { name: "hill.svg" }),
    ).toBeVisible();
  });

  test(`WEB-E2E-250 weeks later: changed, gone, asleep (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    const reads = await keep(page, {
      "march.svg": { at: LATER },
      "old-logo.svg": { asleep: true },
    });
    const task = await answered(
      page,
      "Sales fell in March:\n\n![Sales](march.svg)\n\nTwo ideas:\n\n![First](draft.svg)\n![Second](old-logo.svg)",
    );
    // Weeks later: a page of its own, whose reads are the only ones counted.
    await page.goto("about:blank");
    reads.length = 0;
    await page.goto(task);
    await expect(
      page.getByRole("button", {
        name: "Open march.svg. Changed since this answer",
      }),
    ).toBeVisible();
    await expect(page.getByText("Not in the workspace now")).toBeVisible();
    await expect(page.getByRole("button", { name: /draft\.svg/ })).toHaveCount(
      0,
    );
    const asleep = page.getByRole("button", {
      name: "Open old-logo.svg. Press to open",
    });
    await expect(asleep).toBeVisible();
    await expect(drawn(page)).toHaveCount(0);
    // Nothing the page read by itself could wake the sandbox.
    expect(reads.length).toBeGreaterThan(0);
    expect(reads.every(({ quiet, bytes }) => quiet && !bytes)).toBe(true);
    expect(await sideways(page)).toBeLessThanOrEqual(0);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `shown-files-later-${width}`);
    // The press wakes it: the panel shows the file, and the answer its picture.
    await asleep.click();
    await expect(
      page
        .getByRole("complementary", { name: "Files" })
        .getByRole("img", { name: "old-logo.svg" }),
    ).toBeVisible();
    await expect(drawn(page)).toHaveCount(1);
  });
}

test("WEB-E2E-250 the first of two answers keeps its words, not the newer picture", async ({
  page,
}) => {
  await signIn(page);
  const file: Kept = {};
  await keep(page, { "chart.svg": file });
  const task = await answered(page, "![Sales to March](chart.svg)");
  await expect(drawn(page)).toHaveCount(1);
  // Drawn again between the first answer's end, which the front stamps up to a second ahead, and the second's.
  await page.waitForTimeout(1100);
  file.at = new Date().toISOString();
  await answered(page, "![Sales to May](chart.svg)", task);
  await expect(
    page.getByRole("button", {
      name: "Open chart.svg. Changed since this answer",
    }),
  ).toHaveCount(1);
  await expect(
    page.getByRole("button", { name: "Open chart.svg: Sales to May" }),
  ).toBeVisible();
  await expect(drawn(page)).toHaveCount(1);
});

test("WEB-E2E-251 a picture from elsewhere is never asked for", async ({
  page,
}) => {
  await signIn(page);
  const asked: string[] = [];
  page.on("request", (request) => asked.push(request.url()));
  const reads = await keep(page, {});
  await answered(
    page,
    "![a](https://pixel.example.invalid/p.png)\n\n![b](//pixel.example.invalid/p.png)\n\n![c](/api/v1/auth/tokens)\n\n![d](../../etc/passwd)\n\nThe end.",
  );
  await expect(page.getByText("The end.", { exact: true })).toBeVisible();
  await expect(
    page.getByText("a (https://pixel.example.invalid/p.png)"),
  ).toBeVisible();
  expect(asked.filter((url) => url.includes("pixel.example"))).toEqual([]);
  expect(asked.filter((url) => url.includes("auth/tokens"))).toEqual([]);
  expect(reads).toEqual([]);
});

test("WEB-E2E-251 while the answer is written, nothing below its picture moves and it is read once", async ({
  page,
}) => {
  await signIn(page);
  const reads = await keep(page, { "chart.svg": {} });
  const task = await createConversation(page);
  await page.goto(task);
  await page
    .getByRole("textbox", { name: "Message" })
    .fill(
      `Show files\nHere:\n\n![Sales](chart.svg)\n\n${"The numbers come from sales.csv. ".repeat(12)}`,
    );
  await page.getByRole("button", { name: "Send", exact: true }).click();
  // The frame has its size from its first moment on, with the picture or without.
  await page.locator(".shown-frame").first().waitFor();
  const first = await page.locator(".shown-frame").first().boundingBox();
  await expect(drawn(page)).toHaveCount(1);
  const later = await page.locator(".shown-frame").first().boundingBox();
  expect(later?.height).toBe(first?.height);
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
    timeout: 20_000,
  });
  // Once while it is written and once for the finished turn: its size; its bytes only once.
  expect(reads.every(({ path }) => path === "chart.svg")).toBe(true);
  expect(reads.filter(({ bytes }) => bytes)).toHaveLength(1);
  expect(reads.filter(({ bytes }) => !bytes).length).toBeLessThanOrEqual(2);
});

test("WEB-E2E-251 an answer without a file loads none of the new code", async ({
  page,
}) => {
  await signIn(page);
  await keep(page, { "chart.svg": {} });
  const holding = async () => {
    // Which of the page's scripts hold the row's own class: only the part that draws it.
    const urls = await page.evaluate(() =>
      performance
        .getEntriesByType("resource")
        .map(({ name }) => name)
        .filter((name) => name.includes("/_next/static/") && /\.js/.test(name)),
    );
    const bodies = await Promise.all(
      urls.map(async (url) => (await page.request.get(url)).text()),
    );
    return bodies.filter((body) => body.includes("Changed since this answer"))
      .length;
  };
  await answered(page, "Nothing to show, only [a page](https://example.com).");
  await expect(page.getByText("Nothing to show, only a page.")).toBeVisible();
  expect(await holding()).toBe(0);
  await answered(page, "![Sales](chart.svg)");
  await expect(drawn(page)).toHaveCount(1);
  expect(await holding()).toBe(1);
});

test("WEB-E2E-272 a file that this person may not read is a card, and nothing of it is on the page", async ({
  page,
}) => {
  await signIn(page);
  const reads = await keep(page, { "salaries.svg": { refused: true } });
  await answered(page, "![Salaries](salaries.svg)");
  const card = page.getByRole("button", {
    name: "Open salaries.svg. Image",
    exact: true,
  });
  await expect(card).toBeVisible();
  await expect(drawn(page)).toHaveCount(0);
  expect(reads.filter(({ bytes }) => bytes)).toEqual([]);
  // Nor does the press show it: the panel asks the same gateway.
  await card.click();
  const panel = page.getByRole("complementary", { name: "Files" });
  await expect(
    panel.getByText("You no longer have access to this workspace's files."),
  ).toBeVisible();
  await expect(panel.getByRole("img", { name: "salaries.svg" })).toHaveCount(0);
  expect(reads.filter(({ bytes }) => bytes)).toEqual([]);
});

test("WEB-E2E-272 an SVG opened in a tab of its own reaches neither the page nor its session", async ({
  page,
  context,
}) => {
  await signIn(page);
  await keep(page, { "chart.svg": {} });
  await answered(page, "![Sales](chart.svg)");
  await expect(drawn(page)).toHaveCount(1);
  await page.getByRole("button", { name: "Open chart.svg: Sales" }).click();
  const large = page
    .getByRole("complementary", { name: "Files" })
    .getByRole("img", { name: "chart.svg" });
  await expect(large).toBeVisible();
  // What "Open image in new tab" opens is the picture's own address, in the answer and in the panel.
  for (const picture of [drawn(page), large]) {
    const address = (await picture.getAttribute("src")) ?? "";
    expect(address).toMatch(/^data:image\/svg\+xml;base64,/);
    const tab = await context.newPage();
    await tab.goto(address);
    const place = await tab.evaluate(() => {
      let cookies: string;
      try {
        cookies = document.cookie;
      } catch {
        cookies = "refused";
      }
      return { origin: self.origin, cookies, opener: window.opener !== null };
    });
    // An origin of its own, so its script, if a browser runs it, is nobody here.
    expect(place.origin).toBe("null");
    expect(["", "refused"]).toContain(place.cookies);
    expect(place.opener).toBe(false);
    await tab.close();
  }
  expect(await page.title()).not.toBe("ran");
});

for (const [width, height] of WIDTHS) {
  test(`WEB-E2E-279 thirty-two pictures are read as they near the screen (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    const names = Array.from({ length: 32 }, (_, at) => `chart-${at + 1}.svg`);
    const reads = await keep(
      page,
      Object.fromEntries(names.map((name) => [name, {}])),
    );
    const read = () =>
      new Set(reads.filter(({ bytes }) => bytes).map(({ path }) => path)).size;
    const task = await answered(
      page,
      names.map((name, at) => `![Chart ${at + 1}](${name})`).join("\n"),
    );
    await page.goto("about:blank");
    reads.length = 0;
    await page.goto(task);
    await expect(drawn(page)).toHaveCount(4);
    const more = page.getByRole("button", { name: "Show 28 more" });
    await more.scrollIntoViewIfNeeded();
    expect(read()).toBe(4);
    await more.click();
    await expect(
      page.getByRole("button", { name: "Open chart-5.svg: Chart 5" }),
    ).toBeFocused();
    await expect.poll(read).toBeGreaterThan(4);
    // Those far below wait: nothing more is read while nobody scrolls.
    await page.waitForTimeout(700);
    const near = read();
    expect(near).toBeLessThan(32);
    await expect(page.locator(".shown-frame")).toHaveCount(32);
    expect(await sideways(page)).toBeLessThanOrEqual(0);
    for (const name of names)
      await page
        .getByRole("button", { name: new RegExp(`^Open ${name}: `) })
        .scrollIntoViewIfNeeded();
    await expect(drawn(page)).toHaveCount(32);
    expect(reads.filter(({ bytes }) => bytes)).toHaveLength(32);
    expect(reads.every(({ quiet }) => quiet)).toBe(true);
  });
}

/** A real screenshot's size: 1280 x 800, a band of it a photo that doesn't press together, in all about a megabyte. */
const photo = (page: Page) =>
  page.evaluate(() => {
    const canvas = document.createElement("canvas");
    [canvas.width, canvas.height] = [1280, 800];
    const pen = canvas.getContext("2d");
    if (!pen) throw new Error("No canvas");
    pen.fillStyle = "#f4f5f7";
    pen.fillRect(0, 0, 1280, 800);
    const band = pen.createImageData(1280, 256);
    for (let at = 0; at < band.data.length; at += 65_536)
      crypto.getRandomValues(band.data.subarray(at, at + 65_536));
    for (let at = 3; at < band.data.length; at += 4) band.data[at] = 255;
    pen.putImageData(band, 0, 0);
    return canvas.toDataURL("image/png").split(",")[1] ?? "";
  });

// WEB-U-890 in a browser: the unit tests were green while the page still held every byte, in React's and the query's hands.
test("WEB-E2E-382 a page that shows forty screenshots of a megabyte doesn't hold them", async ({
  page,
}) => {
  await page.addInitScript(() => {
    const make = window.createImageBitmap.bind(window);
    Object.assign(window, { madeHere: 0 });
    window.createImageBitmap = ((...given: Parameters<typeof make>) => {
      (window as unknown as { madeHere: number }).madeHere += 1;
      return make(...given);
    }) as typeof make;
  });
  await signIn(page);
  const body = Buffer.from(await photo(page), "base64");
  expect(body.length).toBeGreaterThan(900_000);
  const names = Array.from({ length: 40 }, (_, at) => `screen-${at + 1}.png`);
  const reads = await keep(
    page,
    Object.fromEntries(names.map((name) => [name, { body }])),
  );
  await answered(
    page,
    names.map((name, at) => `![Screen ${at + 1}](${name})`).join("\n"),
  );
  await page.getByRole("button", { name: "Show 36 more" }).click();
  for (const name of names)
    await page
      .getByRole("button", { name: new RegExp(`^Open ${name}: `) })
      .scrollIntoViewIfNeeded();
  await expect(drawn(page)).toHaveCount(40);
  expect(reads.filter(({ bytes }) => bytes)).toHaveLength(40);
  const session = await page.context().newCDPSession(page);
  // Forty megabytes were read: what the page can still reach of them, all its garbage gone.
  await expect
    .poll(
      async () => {
        await session.send("HeapProfiler.collectGarbage");
        const held = (await session.send("Runtime.getHeapUsage")) as {
          backingStorageSize?: number;
        };
        return held.backingStorageSize ?? Number.NaN;
      },
      { timeout: 15_000 },
    )
    .toBeLessThan(8_000_000);
  // Each copy was made by the page's worker: on the page's own thread they hold up the scrolling.
  expect(
    await page.evaluate(
      () => (window as unknown as { madeHere: number }).madeHere,
    ),
    "copies made on the page's own thread",
  ).toBe(0);
});

test("WEB-E2E-391 still pictures no copy could be made of are bounded: past 96 MB one is its card, and a press opens it", async ({
  page,
}) => {
  await page.addInitScript(() =>
    Object.defineProperty(window, "Worker", { value: undefined }),
  );
  await signIn(page);
  // A picture's bytes may go on after its end: nearly ten megabytes each.
  const body = Buffer.concat([
    Buffer.from(await photo(page), "base64"),
    Buffer.alloc(9_000_000),
  ]);
  const names = Array.from({ length: 12 }, (_, at) => `screen-${at + 1}.png`);
  await keep(page, Object.fromEntries(names.map((name) => [name, { body }])));
  await answered(
    page,
    names.map((name, at) => `![Screen ${at + 1}](${name})`).join("\n"),
  );
  await page.getByRole("button", { name: "Show 8 more" }).click();
  for (const name of names)
    await page
      .getByRole("button", { name: new RegExp(`^Open ${name}`) })
      .scrollIntoViewIfNeeded();
  const bound = Math.floor((96 * 1024 * 1024) / body.length);
  expect(bound).toBeLessThan(names.length);
  await expect(drawn(page)).toHaveCount(bound);
  const card = page
    .getByRole("listitem")
    .filter({ hasNot: page.getByRole("img") })
    .filter({ hasText: /screen-\d+\.png/ })
    .first();
  await expect(card).toContainText("MB");
  await capture(page, "WEB-E2E-391-the-card");
  await card.getByRole("button", { name: /^Open screen-/ }).click();
  await expect(
    page.getByRole("complementary").getByRole("img", { name: /screen-\d+/ }),
  ).toBeVisible();
  await capture(page, "WEB-E2E-391-opened");
});

test("WEB-E2E-273 another task of the same workspace draws the file again: the older answer has the card", async ({
  page,
}) => {
  await signIn(page);
  const file: Kept = {};
  await keep(page, { "chart.svg": file });
  const first = await answered(page, "![Sales to March](chart.svg)");
  await expect(drawn(page)).toHaveCount(1);
  const made = await page.request.post("/api/v1/conversations", {
    headers: { "Idempotency-Key": randomUUID() },
    // The front names a task's own workspace as the task.
    data: {
      title: "The same workspace",
      model_route: "local",
      workspace_id: idOf(first),
    },
  });
  expect(made.status()).toBe(201);
  const second = `/c/${((await made.json()) as { id: string }).id}`;
  // Drawn again after the first task's answer, which the front stamps up to a second ahead, and before the second's.
  await page.waitForTimeout(1100);
  file.at = new Date().toISOString();
  await answered(page, "![Sales to May](chart.svg)", second);
  await expect(drawn(page)).toHaveCount(1);
  await page.goto(first);
  await expect(
    page.getByRole("button", {
      name: "Open chart.svg. Changed since this answer",
    }),
  ).toBeVisible();
  await expect(drawn(page)).toHaveCount(0);
});

test("WEB-E2E-273 a helper's file shows on its own page, and is not there in the lead's answer", async ({
  page,
}) => {
  await resetFront(page.request, ["agent-teams"]);
  await signIn(page);
  // A helper with a copy of its own: its file isn't in the lead's workspace until the lead takes it over.
  const files: Record<string, Kept> = {};
  await keep(page, files);
  const listed = await page.request.get("/api/v1/conversations?scope=top");
  const { items } = (await listed.json()) as {
    items: { id: string; title?: string | null }[];
  };
  const lead = items.find(({ title }) => title === "Report on Q3")?.id ?? "";
  const team = await page.request.get(`/api/v1/conversations/${lead}/team`);
  const { helpers } = (await team.json()) as {
    helpers: { name: string; conversation: string }[];
  };
  const helper =
    helpers.find(({ name }) => name === "researcher")?.conversation ?? "";
  files["figures.svg"] = { task: helper };
  const say = async (task: string, markdown: string) => {
    const sent = await page.request.post(
      `/api/v1/conversations/${task}/messages`,
      {
        headers: { "Idempotency-Key": randomUUID() },
        data: { text: `Show files\n${markdown}`, attachments: [] },
      },
    );
    expect(sent.status()).toBe(202);
    await page.goto(`/c/${task}`);
  };
  await say(helper, "![Q3 by region](figures.svg)");
  await expect(drawn(page)).toHaveCount(1);
  await say(lead, "The researcher drew it:\n\n![Q3 by region](figures.svg)");
  await expect(
    page.getByText("The researcher drew it:", { exact: true }),
  ).toBeVisible();
  await expect(page.getByText("Not in the workspace now")).toBeVisible();
  // It never was there: "no longer" would be wrong.
  await expect(page.getByText(/no longer/i)).toHaveCount(0);
  await expect(drawn(page)).toHaveCount(0);
});

test("WEB-E2E-274 Tab reaches each file once, in the answer's order", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await signIn(page);
  await keep(page, { "a.svg": {}, "b.svg": {}, "report.pdf": {} });
  await answered(
    page,
    "![First](a.svg)\n![Second](b.svg)\n\n[Report](report.pdf)\n\n![Third](gone.svg)",
  );
  await expect(drawn(page)).toHaveCount(2);
  await expect(page.getByText("Not in the workspace now")).toBeVisible();
  const stops = (await tabWalk(page)).filter(({ label }) =>
    /^button "Open (a\.svg|b\.svg|report\.pdf|gone\.svg)/.test(label),
  );
  expect(stops.map(({ label }) => label.split(/[ :]/)[2])).toEqual([
    "a.svg",
    "b.svg",
    "report.pdf.",
  ]);
  for (const stop of stops) {
    expect(stop.visible, stop.label).toBe(true);
    expect(stop.covered, stop.label).toBe(false);
    expect(stop.indicated, stop.label).toBe(true);
  }
});

test("WEB-E2E-274 every card says its state in each of the ten languages, on a phone", async ({
  page,
}) => {
  test.slow();
  await page.setViewportSize({ width: 390, height: 844 });
  await signIn(page);
  await keep(page, {
    "march.svg": { at: LATER },
    "old-logo.svg": { asleep: true },
    "report.pdf": {},
  });
  const task = await answered(
    page,
    "![Sales](march.svg)\n![First](draft.svg)\n![Second](old-logo.svg)\n[Report](report.pdf)\n![Fifth](fifth.svg)",
  );
  const said = new Map<string, string>();
  for (const code of "en es fr ja ko ms ta th vi zh-Hans".split(" ")) {
    await page.evaluate(
      (value) => localStorage.setItem("tensorquay-language", value),
      code,
    );
    await page.goto(task);
    await expect(page.locator("html")).toHaveAttribute("lang", code);
    const row = page.locator(".shown-files");
    await expect(row.locator("li")).toHaveCount(4);
    // Each card has its state, which only a finished read can say, and nothing stands out of the screen.
    await expect(row.locator(".shown-card-words")).toHaveCount(4);
    await expect(row.locator("div.shown-card")).toHaveCount(1);
    expect(await sideways(page), code).toBeLessThanOrEqual(0);
    expect(await axeViolations(page), code).toEqual([]);
    const words = (
      await row.locator(".shown-card-words .muted").allInnerTexts()
    ).concat(await page.locator(".shown-more").innerText());
    expect(words, code).toHaveLength(5);
    said.set(code, words.join("\n"));
    await capture(page, `shown-files-later-${code}`);
  }
  // Ten languages, ten different texts: none shows the English one.
  expect(new Set(said.values()).size).toBe(10);
});

// The answer a model wrote on 2 January 2027, asked for a drawing and "show me": its picture, then a list of its files with
// the picture's own in it. The whole conversation gave way to "This panel could not be displayed.", at every visit.
const DRAGON = [
  "## 🐉 Jade Dragon",
  "An original vector illustration featuring emerald scales, golden horns, fiery accents, and a glowing harvest moon.",
  "![Jade Dragon illustration](dragon.png)",
  "### Download",
  "- [SVG — Editable, infinitely scalable vector](dragon.svg)\n- [PNG — High-resolution image (1200 × 1200)](dragon.png)\n- [PDF — Print-ready vector artwork](dragon.pdf)",
].join("\n\n");

/** A real PNG of so many pixels each way, every one of its own colour: 1200 come to more than 4 MB, as the dragon's did. */
function png(side: number): Buffer {
  const part = (name: string, data: Buffer) => {
    const body = Buffer.concat([Buffer.from(name), data]);
    const [length, sum] = [Buffer.alloc(4), Buffer.alloc(4)];
    length.writeUInt32BE(data.length);
    sum.writeUInt32BE(crc32(body));
    return Buffer.concat([length, body, sum]);
  };
  const head = Buffer.alloc(13);
  head.writeUInt32BE(side, 0);
  head.writeUInt32BE(side, 4);
  head.set([8, 2], 8);
  const line = () => Buffer.concat([Buffer.alloc(1), randomBytes(side * 3)]);
  return Buffer.concat([
    Buffer.from("89504e470d0a1a0a", "hex"),
    part("IHDR", head),
    part(
      "IDAT",
      deflateSync(Buffer.concat(Array.from({ length: side }, line))),
    ),
    part("IEND", Buffer.alloc(0)),
  ]);
}

for (const [width, height] of WIDTHS)
  test(`WEB-E2E-410 an answer that names its picture twice stays: live, after a reload, beside the panel (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    await keep(page, {
      "dragon.svg": {},
      "dragon.png": { body: png(1200) },
      "dragon.pdf": {},
    });
    await page.goto(await createConversation(page));
    const box = page.getByRole("textbox", { name: "Message", exact: true });
    await box.fill(`Show files\n${DRAGON}`);
    await box.press("Enter");
    const answer = page.locator(".assistant-text");
    const stands = async () => {
      await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
        timeout: 20_000,
      });
      await expect(
        answer.getByRole("heading", { name: "Download" }),
      ).toBeVisible();
      // Each picture once, a card for the document, and the picture's second mention as a link.
      await expect(drawn(page)).toHaveCount(2);
      await expect(answer.locator("li[data-picture]")).toHaveCount(2);
      await expect(answer.locator("li[data-card]")).toHaveCount(1);
      await expect(
        answer.getByRole("button", { name: /^PNG — High-resolution/ }),
      ).toHaveClass("file-link");
      await expect(page.getByText("could not be displayed")).toHaveCount(0);
    };
    await stands();
    await capture(page, `shown-files-twice-${width}`);
    await page.reload();
    await stands();
    await answer.getByRole("button", { name: /^PNG — High/ }).click();
    await expect(
      page.getByRole("complementary", { name: "Files" }),
    ).toBeVisible();
    await expect(page.getByText("could not be displayed")).toHaveCount(0);
  });
