import { randomUUID } from "node:crypto";
import { readFileSync } from "node:fs";
import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import { settled } from "./motion";
import { createConversation, signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-192: a task's header on a phone has two rows in every language and every state: menu, title, state, folder
// and "…", then model, Thinking (where the model has levels, ADR-0047), environment and a desktop task's Screen. What
// is too long for it is said in the page.
const LANGUAGES = [
  "en",
  "es",
  "fr",
  "ja",
  "ko",
  "ms",
  "ta",
  "th",
  "vi",
  "zh-Hans",
] as const;
type Language = (typeof LANGUAGES)[number];
const WIDTHS = [320, 390, 768] as const;

const copy = (language: Language) =>
  (
    JSON.parse(readFileSync(`src/i18n/locales/${language}.json`, "utf8")) as {
      messages: Record<string, string>;
    }
  ).messages;

/** The longest run of plain words in a message, so a sentence is found whatever its numbers are. */
function words(language: Language, key: string): string {
  const message = copy(language)[key];
  if (!message) throw new Error(`${key} is missing in ${language}`);
  const pieces = [""];
  let depth = 0;
  for (const letter of message) {
    if (letter === "{" && depth++ === 0) pieces.push("");
    if (depth === 0) pieces[pieces.length - 1] += letter;
    if (letter === "}") depth--;
  }
  const longest = pieces
    .map((piece) => piece.replace(/^[\s·;,.:]+|[\s·;,.:]+$/g, ""))
    .sort((a, b) => b.length - a.length)[0];
  if (!longest) throw new Error(`${key} has no words in ${language}`);
  return longest;
}

async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await settled(page);
  await mkdir(directory, { recursive: true });
  await page.screenshot({ path: join(directory, `phone-header-${name}.png`) });
}

/** The page in `language`, read again: a stored state is there as before. */
async function open(page: Page, url: string, language: Language) {
  await page.evaluate(
    (code) => localStorage.setItem("tensorquay-language", code),
    language,
  );
  await page.goto(url);
  await expect(page.locator("html")).toHaveAttribute("lang", language);
  // Named once their lists have come: the widths are the final ones. The model, Thinking and the environment.
  await expect(
    page.locator(".conversation-bar .header-choices .picker-button"),
  ).toHaveCount(3);
  await page.waitForLoadState("domcontentloaded");
  await page.evaluate(() => document.fonts.ready);
}

/** The header as a person sees it: each part's box, the rows they make, and the state's word. */
function header(page: Page) {
  return page.evaluate(async () => {
    // What the next frame paints at this width, not the moment before the header has measured it (found on 22 Dec 2026).
    await new Promise<void>((done) =>
      requestAnimationFrame(() => requestAnimationFrame(() => done())),
    );
    const bar = document.querySelector<HTMLElement>(".conversation-bar")!;
    const all = (selector: string) => [
      ...bar.querySelectorAll<HTMLElement>(selector),
    ];
    const box = (element: HTMLElement | undefined) => {
      if (!element) return null;
      const { left, right, top, bottom, width } =
        element.getBoundingClientRect();
      return { left, right, width, middle: (top + bottom) / 2 };
    };
    const toggles = all(".files-toggle");
    const state = all('.conversation-status > [role="group"]')[0];
    const title = all("h1")[0];
    const names = all(".header-choices .picker-name").filter(
      (name) => name.offsetParent !== null,
    );
    const parts = {
      menu: box(all(".conversation-bar-main > button")[0]),
      title: box(title),
      state: box(state),
      folder: box(toggles.at(-1)),
      more: box(
        all('button[aria-haspopup="menu"]')
          .filter((button) => !button.closest(".header-choices"))
          .at(-1),
      ),
      // The model, Thinking (the route offers levels, ADR-0047) and the environment, in that order.
      model: box(all(".header-choices .picker-button")[0]),
      thinking: box(all(".header-choices [data-yield] .picker-button")[0]),
      environment: box(all(".header-choices .picker-button").at(-1)),
      ...(toggles.length > 1 ? { screen: box(toggles[0]) } : {}),
    };
    return {
      parts,
      stateCut: state ? state.scrollWidth > state.clientWidth + 1 : false,
      namesCut: names.some((name) => name.scrollWidth > name.clientWidth + 1),
      sideways: document.documentElement.scrollWidth - innerWidth,
      width: innerWidth,
    };
  });
}

/**
 * What is wrong with the header, in words; nothing when it is right. `whole`: a state whose word is never cut, where the
 * title gives way completely if it must. `tall`: text at 200 %, where rows may be added but nothing may be lost.
 */
async function faults(
  page: Page,
  { whole = false, tall = false }: { whole?: boolean; tall?: boolean } = {},
): Promise<string[]> {
  const { parts, stateCut, namesCut, sideways, width } = await header(page);
  const found: string[] = [];
  const top = ["menu", "title", "state", "folder", "more"];
  const gone = (name: string) => whole && name === "title";
  const shown = Object.entries(parts).flatMap(([name, box]) => {
    // From 768 px the side list is always on the screen, so the header has no menu button (decided on 20 Dec 2026).
    if (name === "menu" && width >= 768) {
      if (box && box.width > 1) found.push("a menu button at 768 px");
      return [];
    }
    if (!box) {
      found.push(`${name} is missing`);
      return [];
    }
    // "Ready" and "Done" may be off the screen (1 px), and the title may give way to a word that is never cut.
    if (box.width <= 1) {
      if (name !== "state" && !gone(name)) found.push(`${name} has no width`);
      return [];
    }
    if (box.left < -1 || box.right > width + 1)
      found.push(`${name} leaves the screen`);
    return [{ name, ...box }];
  });
  const rows: (typeof shown)[] = [];
  for (const part of [...shown].sort((a, b) => a.middle - b.middle)) {
    const row = rows.at(-1);
    if (row?.[0] && part.middle - row[0].middle < 14) row.push(part);
    else rows.push([part]);
  }
  if (!tall) {
    const said = rows.map((row) =>
      [...row]
        .sort((a, b) => a.left - b.left)
        .map(({ name }) => name)
        .join(" "),
    );
    const first = top.filter((name) => shown.some((one) => one.name === name));
    const second = ["model", "thinking", "environment", "screen"].filter(
      (name) => shown.some((one) => one.name === name),
    );
    if (width >= 768) {
      if (rows.length !== 1) found.push(`rows: ${said.join(" / ")}`);
    } else if (said.join(" / ") !== `${first.join(" ")} / ${second.join(" ")}`)
      found.push(`rows: ${said.join(" / ")}`);
    const title = parts.title?.width ?? 0;
    if (!whole && title < 47) found.push(`title ${Math.round(title)} px`);
  }
  for (const row of rows) {
    const line = [...row].sort((a, b) => a.left - b.left);
    line.forEach((part, index) => {
      const next = line[index + 1];
      if (next && part.right > next.left + 1)
        found.push(`${part.name} lies over ${next.name}`);
    });
  }
  // At 320 px a running or waiting state may be cut; from 390 px on, where it says that something is wrong, and at
  // twice the text size, where the header may take more rows, never (decided on 20 Dec 2026).
  if (stateCut && (whole || tall || width >= 390))
    found.push("the state is cut");
  if (namesCut) found.push("a model's or environment's name is cut");
  if (sideways > 0) found.push(`the page scrolls ${sideways} px sideways`);
  return found;
}

async function send(page: Page, text: string) {
  const input = page.locator(".composer textarea, form textarea").first();
  await input.fill(text);
  await input.press("Enter");
}

async function fixture(page: Page, url: string, path: string, data = {}) {
  const id = url.split("/").at(-1);
  const answer = await page.request.post(
    `/api/v1/conversations/${id}/_fixture/${path}`,
    { data },
  );
  expect(answer.status()).toBe(200);
}

async function desktopTask(page: Page): Promise<string> {
  const made = await page.request.post("/api/v1/conversations", {
    headers: { "Idempotency-Key": randomUUID() },
    data: {
      title: "Workspace review",
      model_route: "local",
      template: "desktop",
    },
  });
  expect(made.status()).toBe(201);
  return `/c/${((await made.json()) as { id: string }).id}`;
}

/** Each state the gateway keeps, so a reload in another language shows it again. */
const STATES: {
  name: string;
  whole?: boolean;
  make: (page: Page, url: string) => Promise<void>;
}[] = [
  { name: "ready", make: () => Promise.resolve() },
  { name: "working", make: (page) => send(page, "Wait for cancellation") },
  {
    name: "waiting for a slot",
    make: (page) => send(page, "Wait for a free slot"),
  },
  {
    name: "starting",
    make: async (page, url) => {
      await send(page, "Wait for a free slot");
      await expect(
        page.locator(".conversation-status .run-mark"),
      ).toBeVisible();
      for (let step = 0; step < 3; step++)
        await fixture(page, url, "admission");
    },
  },
  {
    name: "stopped",
    whole: true,
    make: async (page) => {
      await send(page, "Wait for cancellation");
      await page.getByRole("button", { name: "Stop", exact: true }).click();
      await expect(page.getByLabel("Run status")).toContainText("Stopped");
    },
  },
  {
    name: "failed",
    whole: true,
    make: async (page) => {
      await send(page, "Fail with repeated_failure");
      await expect(page.getByLabel("Run status")).toContainText("Failed");
    },
  },
];

for (const desktop of [false, true])
  for (const { name, whole = false, make } of STATES)
    test(`WEB-E2E-192 the header has two rows on a phone: ${name}${desktop ? ", a desktop task" : ""}`, async ({
      page,
      request,
    }) => {
      test.setTimeout(240_000);
      await resetFront(request, desktop ? ["desktop"] : []);
      await page.emulateMedia({ reducedMotion: "reduce" });
      await signIn(page);
      const url = desktop
        ? await desktopTask(page)
        : await createConversation(page);
      await page.goto(url);
      await make(page, url);
      // The mark says that the state has come; a state that is over has none.
      if (["working", "waiting for a slot", "starting"].includes(name))
        await expect(
          page.locator(".conversation-status .run-mark"),
        ).toBeVisible();
      const wrong: string[] = [];
      for (const language of LANGUAGES) {
        await page.setViewportSize({ width: 320, height: 568 });
        await open(page, url, language);
        for (const width of WIDTHS) {
          await page.setViewportSize({ width, height: 568 });
          await settled(page);
          for (const fault of await faults(page, { whole }))
            wrong.push(`${language} ${width}: ${fault}`);
        }
        if (["en", "ta", "fr"].includes(language)) {
          await page.setViewportSize({ width: 320, height: 568 });
          await capture(
            page,
            `${name.replaceAll(" ", "-")}${desktop ? "-desktop" : ""}-${language}-320`,
          );
        }
      }
      expect(wrong).toEqual([]);
    });

// The gateway never had these two: they are this page's own, so the width changes under them instead of a reload.
for (const [name, key] of [
  ["not sent", "run.notSent"],
  ["sending", "run.sending"],
] as const)
  test(`WEB-E2E-192 the header has two rows on a phone: ${name}`, async ({
    page,
  }) => {
    test.setTimeout(240_000);
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    await page.route("**/api/v1/conversations/*/messages", (route) =>
      name === "sending"
        ? new Promise<void>(() => undefined)
        : route.fulfill({
            status: 409,
            json: {
              error: {
                code: "workspace_busy",
                message: "Busy.",
                retryable: true,
              },
            },
          }),
    );
    const wrong: string[] = [];
    for (const language of LANGUAGES) {
      await open(page, url, language);
      await send(page, "Hello");
      const state = page.locator('.conversation-status > [role="group"]');
      await expect
        .poll(() =>
          state.evaluate(
            (group) => `${group.dataset.short ?? ""} ${group.textContent}`,
          ),
        )
        .toContain(copy(language)[key]);
      for (const width of WIDTHS) {
        await page.setViewportSize({ width, height: 568 });
        await settled(page);
        for (const fault of await faults(page, { whole: name === "not sent" }))
          wrong.push(`${language} ${width}: ${fault}`);
      }
    }
    expect(wrong).toEqual([]);
  });

test("WEB-E2E-192 long names give way to icons, on one row with Screen", async ({
  page,
  request,
}) => {
  await resetFront(request, ["desktop"]);
  await page.setViewportSize({ width: 320, height: 568 });
  await signIn(page);
  await page.route("**/api/v1/models*", async (route) => {
    // The fake front names its routes by no display name, so the page's "Local model" is made from the route's
    // name: the long name is set as the route's display name, where a real one would be.
    const answer = await route.fetch();
    const listed = (await answer.json()) as {
      items: { name: string; display_name: string | null }[];
    };
    for (const item of listed.items)
      if (item.name === "local")
        item.display_name = "The long name of a large local model";
    await route.fulfill({ response: answer, json: listed });
  });
  const url = await desktopTask(page);
  await page.goto(url);
  const model = page.locator(".conversation-bar .picker-button").first();
  await expect(model).toHaveAccessibleName(/The long name of a large/);
  await settled(page);
  expect(await faults(page)).toEqual([]);
  await expect(model.locator(".picker-icon")).toBeVisible();
  await expect(model.locator(".picker-name")).toBeHidden();
  // Thinking gave way before the model's name did (WEB-U-708).
  const thinking = page.locator(
    ".conversation-bar [data-yield] .picker-button",
  );
  await expect(thinking.locator(".picker-icon")).toBeVisible();
  await expect(thinking.locator(".picker-name")).toBeHidden();
  await capture(page, "long-names-320");
});

/** Where the sentence `key` is in the header, or isn't in the page whole and in sight, in any language and width. */
async function saidElsewhere(
  page: Page,
  url: string,
  key: string,
): Promise<string[]> {
  const wrong: string[] = [];
  for (const language of LANGUAGES)
    for (const width of WIDTHS) {
      await page.setViewportSize({ width, height: 568 });
      await open(page, url, language);
      const sentence = page
        .locator(".conversation-page > :not(.conversation-bar)")
        .getByText(words(language, key));
      // Whole, and in the window without scrolling: a person who waits sees it.
      const seen = await sentence
        .first()
        .waitFor({ state: "visible", timeout: 2_000 })
        .then(
          () =>
            sentence.first().evaluate((element) => {
              const { left, right, top, bottom } =
                element.getBoundingClientRect();
              return (
                element.scrollWidth <= element.clientWidth + 1 &&
                left >= 0 &&
                right <= innerWidth &&
                top >= 0 &&
                bottom <= innerHeight
              );
            }),
          () => false,
        );
      if (!seen) wrong.push(`${language} ${width}: not in the page`);
      // Off the screen (1 px) the header may keep it: there it is read aloud, once, as it changes.
      if (
        await page
          .locator(".conversation-bar")
          .getByText(words(language, key))
          .evaluateAll((found) =>
            found.some((each) => each.getBoundingClientRect().width > 1),
          )
      )
        wrong.push(`${language} ${width}: still in the header`);
    }
  return wrong;
}

for (const [name, key] of [
  ["its place in the queue", "run.freeSlotAhead"],
  ["that its environment was lost", "run.recoveryIn"],
] as const)
  test(`WEB-E2E-192 the page says ${name}, not the header`, async ({
    page,
  }) => {
    test.setTimeout(120_000);
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    if (key === "run.freeSlotAhead") {
      await send(page, "Wait for a free slot");
      await expect(
        page.locator(".conversation-status .run-mark"),
      ).toBeVisible();
    } else
      await fixture(page, url, "recovery", {
        state: "creating",
        losses: 2,
        retry_in_secs: 600,
      });
    expect(await saidElsewhere(page, url, key)).toEqual([]);
  });

// A lead whose run is over while its team still runs: its words are sentences, and the second is twice as long.
for (const [name, key, reminders] of [
  ["that its lead has yet to finish", "team.leadWaiting", 0],
  ["that its lead stopped without finishing", "team.leadUnfinished", 2],
] as const)
  test(`WEB-E2E-192 the page says ${name}, not the header`, async ({
    page,
    request,
  }) => {
    test.setTimeout(240_000);
    await resetFront(request, ["agent-teams"]);
    await signIn(page);
    const listed = await page.request.get("/api/v1/conversations?scope=top");
    const { items } = (await listed.json()) as {
      items: { id: string; title?: string | null }[];
    };
    const lead = items.find((item) => item.title === "Report on Q3");
    if (!lead) throw new Error("the fake front has no lead");
    const url = `/c/${encodeURIComponent(lead.id)}`;
    // The gateway's reminders, which the lead hasn't answered.
    await page.route("**/team/messages*", async (route) => {
      const answer = await route.fetch();
      const body = (await answer.json()) as { items: { seq: number }[] };
      const last = Math.max(0, ...body.items.map(({ seq }) => seq));
      // With the first page only: a later read asks for what came after it.
      const first = !Number(
        new URL(route.request().url()).searchParams.get("after"),
      );
      for (let index = 1; first && index <= reminders; index++)
        body.items.push({
          seq: last + index,
          type: "notice",
          kind: "lead_unfinished",
          from: { kind: "gateway" },
          to: { kind: "lead" },
          at: "2026-12-16T09:00:00Z",
          text: "The team still runs.",
        } as { seq: number });
      await route.fulfill({ response: answer, json: body });
    });
    await page.goto(url);
    await send(page, "Hello");
    // It only counts once the lead's run is over and the team has had its word.
    await expect(
      page.getByText(words("en", key)).filter({ visible: true }).first(),
    ).toBeVisible();
    expect(await saidElsewhere(page, url, key)).toEqual([]);
    const wrong: string[] = [];
    for (const language of LANGUAGES)
      for (const width of WIDTHS) {
        await page.setViewportSize({ width, height: 568 });
        await open(page, url, language);
        // With two reminders unanswered the word is Stopped, which is never cut. It is judged once it is there: the
        // team's messages, which make it Stopped, come after the page has loaded.
        if (reminders > 0)
          await expect(
            page.locator(".conversation-bar .conversation-status[data-whole]"),
          ).toHaveCount(1);
        for (const fault of await faults(page, { whole: reminders > 0 }))
          wrong.push(`${language} ${width}: ${fault}`);
      }
    expect(wrong).toEqual([]);
  });

// A finished lead never says "Waiting…", not even while its team's messages load: on a slow link a person reads it as
// work going on (decided on 21 Dec 2026, after it showed on every load). Until they are read the state's place is
// empty; then it is the right word, here Stopped.
test("WEB-E2E-192 a finished lead never says Waiting… while its team loads", async ({
  page,
  request,
}) => {
  test.setTimeout(120_000);
  await resetFront(request, ["agent-teams"]);
  await signIn(page);
  const listed = await page.request.get("/api/v1/conversations?scope=top");
  const { items } = (await listed.json()) as {
    items: { id: string; title?: string | null }[];
  };
  const lead = items.find((item) => item.title === "Report on Q3");
  if (!lead) throw new Error("the fake front has no lead");
  const url = `/c/${encodeURIComponent(lead.id)}`;
  let hold = 0;
  // Two reminders the lead hasn't answered, and, when asked, the team's messages slow to come.
  await page.route("**/team/messages*", async (route) => {
    if (hold) await new Promise((resolve) => setTimeout(resolve, hold));
    const answer = await route.fetch();
    const body = (await answer.json()) as { items: { seq: number }[] };
    const last = Math.max(0, ...body.items.map(({ seq }) => seq));
    const first = !Number(
      new URL(route.request().url()).searchParams.get("after"),
    );
    for (let index = 1; first && index <= 2; index++)
      body.items.push({
        seq: last + index,
        type: "notice",
        kind: "lead_unfinished",
        from: { kind: "gateway" },
        to: { kind: "lead" },
        at: "2026-12-16T09:00:00Z",
        text: "The team still runs.",
      } as { seq: number });
    await route.fulfill({ response: answer, json: body });
  });
  await page.goto(url);
  await send(page, "Hello");
  const status = page.locator('.conversation-status > [role="group"]');
  await expect(status).toHaveAttribute(
    "data-short",
    words("en", "run.stopped"),
  );
  // Where the title and Files start: the empty place moves neither of them.
  const starts = () =>
    page.locator(".conversation-bar").evaluate((bar) => {
      const left = (selector: string) =>
        Math.round(
          [...bar.querySelectorAll<HTMLElement>(selector)]
            .at(-1)!
            .getBoundingClientRect().left,
        );
      return { title: left("h1"), files: left(".files-toggle") };
    });
  const wrong: string[] = [];
  for (const width of [320, 390] as const) {
    await page.setViewportSize({ width, height: 568 });
    hold = 1_500;
    await page.reload();
    const seen = new Set<string>();
    let empty: { title: number; files: number } | null = null;
    const until = Date.now() + 3_000;
    while (Date.now() < until) {
      const said = await status
        .evaluate(
          (group: HTMLElement) =>
            `${group.dataset.short ?? ""} | ${group.textContent ?? ""}`,
        )
        .catch(() => "");
      if (said) seen.add(said);
      if (said === " | " && !empty) empty = await starts();
      await page.waitForTimeout(100);
    }
    hold = 0;
    for (const said of seen)
      if (said.includes("Waiting")) wrong.push(`${width}: said ${said}`);
    if (!empty) wrong.push(`${width}: the empty place was never seen`);
    await expect(status).toHaveAttribute(
      "data-short",
      words("en", "run.stopped"),
    );
    const after = await starts();
    if (empty && empty.title !== after.title)
      wrong.push(
        `${width}: the title moved from ${empty.title} to ${after.title}`,
      );
    if (empty && empty.files !== after.files)
      wrong.push(`${width}: Files moved from ${empty.files} to ${after.files}`);
  }
  expect(wrong).toEqual([]);
});

test("WEB-E2E-192 at twice the text size nothing in the header is lost", async ({
  page,
  request,
}) => {
  test.setTimeout(120_000);
  await resetFront(request, ["desktop"]);
  await signIn(page);
  const url = await desktopTask(page);
  await page.goto(url);
  await send(page, "Wait for cancellation");
  await expect(page.locator(".conversation-status .run-mark")).toBeVisible();
  const wrong: string[] = [];
  for (const language of ["en", "ta", "fr"] as const)
    for (const width of [320, 390] as const) {
      await page.setViewportSize({ width, height: 568 });
      await open(page, url, language);
      const before = await page
        .locator(".conversation-bar h1")
        .evaluate((title) => parseFloat(getComputedStyle(title).fontSize));
      // The text's sizes are variables in px, which a larger root size doesn't reach: each is doubled, as a browser's
      // own text zoom does, and the boxes stay.
      await page.evaluate(() => {
        const root = document.documentElement;
        const now = getComputedStyle(root);
        const twice = ["heading", "body", "small", "label", "nav-font"].map(
          (name) => {
            const size = parseFloat(now.getPropertyValue(`--${name}-size`));
            return [`--${name}-size`, `${size * 2}px`] as const;
          },
        );
        for (const [name, size] of twice) root.style.setProperty(name, size);
      });
      // It only counts if the text did grow.
      await expect
        .poll(() =>
          page
            .locator(".conversation-bar h1")
            .evaluate((title) => parseFloat(getComputedStyle(title).fontSize)),
        )
        .toBeGreaterThan(before * 1.9);
      for (const fault of await faults(page, { tall: true }))
        wrong.push(`${language} ${width}: ${fault}`);
      await capture(page, `twice-${language}-${width}`);
    }
  expect(wrong).toEqual([]);
});

test("WEB-E2E-192 with the browser's own text size larger the header keeps its rows", async ({
  page,
  request,
}) => {
  test.setTimeout(120_000);
  await resetFront(request, ["desktop"]);
  await signIn(page);
  const url = await desktopTask(page);
  await page.goto(url);
  await send(page, "Wait for cancellation");
  await expect(page.locator(".conversation-status .run-mark")).toBeVisible();
  // The browser's own setting (Chrome's Font size, "Very large"), not the page's: the root's size is doubled. The
  // text's sizes are in px, so it stays as it is, and what the header measures in rem must not grow under it.
  const cdp = await page.context().newCDPSession(page);
  await cdp.send("Page.setFontSizes", {
    fontSizes: { standard: 32, fixed: 26 },
  });
  const wrong: string[] = [];
  for (const language of ["en", "ta", "fr"] as const)
    for (const width of [320, 390] as const) {
      await page.setViewportSize({ width, height: 568 });
      await open(page, url, language);
      // It only counts if the browser's size did reach the page.
      expect(
        await page.evaluate(() =>
          parseFloat(getComputedStyle(document.documentElement).fontSize),
        ),
      ).toBe(32);
      for (const fault of await faults(page))
        wrong.push(`${language} ${width}: ${fault}`);
      await capture(page, `browser-size-${language}-${width}`);
    }
  expect(wrong).toEqual([]);
});
