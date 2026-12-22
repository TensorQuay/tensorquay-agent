import { readFileSync } from "node:fs";

import { HOLD } from "./front/stream.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

const tamil = JSON.parse(readFileSync("src/i18n/locales/ta.json", "utf8")) as {
  messages: { "composer.waitingFrom": string };
};

/** A waiting message's line in the waiting block, or a not-sent one's under it (design note waiting-messages). */
const ITEM = ".composer-held > li, .composer-others > li";

const TEXT =
  "Also list the tests, tell me which of them are slow, why each one is, and what it would take to make every one of them faster than a second.";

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
];

/**
 * Where a waiting message's line stands: what runs past the card, and which words of the message can be read. Its
 * buttons are its actions (✕; Send again and Dismiss), not the button that holds its words to edit them.
 */
async function line(page: Page) {
  return page
    .locator(ITEM)
    .first()
    .evaluate((item, text) => {
      const card = item.closest(".composer-card")!.getBoundingClientRect();
      const inside = (box: DOMRect, within: DOMRect) =>
        box.left >= within.left - 0.5 &&
        box.right <= within.right + 0.5 &&
        box.top >= within.top - 0.5 &&
        box.bottom <= within.bottom + 0.5;
      const walker = document.createTreeWalker(item, NodeFilter.SHOW_TEXT);
      let node = walker.nextNode();
      while (node && !node.nodeValue?.includes(text)) node = walker.nextNode();
      if (!node) throw new Error("the message isn't in the list");
      const start = node.nodeValue?.indexOf(text) ?? 0;
      const own = node.parentElement!;
      const buttons = [...item.querySelectorAll("button")].filter(
        (button) => !button.contains(own),
      );
      const boxes = [own, own.parentElement!, item].map((box) =>
        box.getBoundingClientRect(),
      );
      const seen = (words: string) => {
        const range = document.createRange();
        const from = start + text.indexOf(words);
        range.setStart(node, from);
        range.setEnd(node, from + words.length);
        return [...range.getClientRects()].every((rect) =>
          boxes.every((box) => inside(rect, box)),
        );
      };
      const words = document.createRange();
      words.setStart(node, start);
      words.setEnd(node, start + text.length);
      const rows = new Set(
        [...words.getClientRects()]
          .filter((rect) => boxes.every((box) => inside(rect, box)))
          .map((rect) => Math.round(rect.top)),
      );
      return {
        past: buttons
          .filter((button) => !inside(button.getBoundingClientRect(), card))
          .map((button) => button.textContent),
        buttons: buttons.length,
        begins: seen("Also list the tests,"),
        rows: rows.size,
        below: buttons.every(
          (button) =>
            button.getBoundingClientRect().top >=
            own.getBoundingClientRect().bottom - 0.5,
        ),
        sharing:
          new Set(
            buttons.map((button) =>
              Math.round(button.getBoundingClientRect().top),
            ),
          ).size === 1,
        touch: Math.min(
          ...buttons.map((button) => button.getBoundingClientRect().height),
        ),
        // Room left beside words that are cut: none, but for the paddings.
        unused:
          own.scrollWidth > own.clientWidth
            ? item.getBoundingClientRect().right -
                Math.max(
                  own.getBoundingClientRect().right,
                  ...buttons.map(
                    (button) => button.getBoundingClientRect().right,
                  ),
                ) >
                24 || card.right - item.getBoundingClientRect().right > 24
            : false,
        page: document.documentElement.scrollWidth - innerWidth,
      };
    }, TEXT);
}

async function inLanguage(page: Page, language: string, url: string) {
  await page.evaluate(
    (code) => localStorage.setItem("tensorquay-language", code),
    language,
  );
  await page.goto(url);
  await expect(page.locator("html")).toHaveAttribute("lang", language);
  await expect(page.locator(ITEM).first()).toBeVisible();
}

/** Stop and send now on a phone: under the messages, the block's whole width, at least 44 px high (WEB-E2E-197). */
async function stopUnder(page: Page) {
  return page.locator(".waiting-block").evaluate((block) => {
    const stop = block.querySelector(".waiting-stop")!.getBoundingClientRect();
    const list = block.querySelector(".composer-held")!.getBoundingClientRect();
    const grid = block.querySelector(".waiting-grid")!.getBoundingClientRect();
    return {
      under: stop.top >= list.bottom - 0.5,
      whole: Math.abs(stop.width - grid.width) < 1,
      high: stop.height >= 44,
    };
  });
}

// WEB-E2E-177: on a phone, a message that waits for the agent can be read. It shared one line with what it waits for and
// its buttons, so at 320 px English showed "Send…", Tamil and French nothing of it, and Cancel ran past the card. Since
// 18.6.0 what it waits for is said once, at the waiting block's top, and the message has only its ✕ beside it.
for (const [state, first] of [
  ["waiting", HOLD],
  ["not sent", "Wait for cancellation"],
] as const)
  test(`WEB-E2E-177 a message that is ${state} can be read on a phone`, async ({
    page,
  }) => {
    test.setTimeout(120_000);
    await page.setViewportSize({ width: 320, height: 700 });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill(first);
    await input.press("Enter");
    const stop = page.getByRole("button", { name: "Stop", exact: true });
    await expect(stop).toBeVisible();
    await input.fill(TEXT);
    await input.press("Enter");
    await expect(page.locator(".composer-held > li")).toHaveCount(1);
    if (state === "not sent") await stop.click();

    // Waiting: the words on two lines of their own, the ✕ beside them. Not sent: the reason and the words, then Send
    // again and Dismiss below, sharing a row.
    const phone =
      state === "waiting"
        ? { past: [], buttons: 1, begins: true, rows: 2, below: false, page: 0 }
        : {
            past: [],
            buttons: 2,
            begins: true,
            rows: 2,
            below: true,
            page: 0,
            sharing: true,
          };
    for (const language of ["en", "ta", "fr", "th"]) {
      await inLanguage(page, language, url);
      expect
        .soft(await line(page), `${language} at 320 px`)
        .toMatchObject(phone);
      if (state === "waiting")
        expect
          .soft(await stopUnder(page), `${language} at 320 px`)
          .toEqual({ under: true, whole: true, high: true });
    }
    // Wider, the words decide: in every language the message can be read, beside its buttons or above them.
    for (const width of [600, 768, 1280]) {
      await page.setViewportSize({ width, height: 800 });
      for (const language of LANGUAGES) {
        await inLanguage(page, language, url);
        expect
          .soft(await line(page), `${language} at ${width} px`)
          .toMatchObject({
            past: [],
            begins: true,
            sharing: true,
            unused: false,
            page: 0,
          });
      }
    }
    // Another person's message begins with their address: the longest lead-in there is. The page shows the person's
    // own, so the test puts the "From …" line another person's would have before its words.
    if (state === "waiting")
      for (const width of [320, 600, 768, 1280]) {
        await page.setViewportSize({ width, height: 800 });
        await inLanguage(page, "ta", url);
        await page.locator(".composer-held .waiting-edit").evaluate(
          (words, from) => {
            const lead = document.createElement("span");
            lead.className = "waiting-from type-small muted";
            lead.textContent = from;
            words.prepend(lead, " ");
          },
          tamil.messages["composer.waitingFrom"].replace(
            "{author}",
            "a.long.name.of.a.colleague@department.example.invalid",
          ),
        );
        expect
          .soft(await line(page), `another person's at ${width} px`)
          .toMatchObject({ past: [], begins: true, unused: false, page: 0 });
      }
    // With room, it stays one line with its buttons.
    await page.setViewportSize({ width: 1280, height: 800 });
    await inLanguage(page, "en", url);
    expect(await line(page), "en at 1280 px").toMatchObject({
      past: [],
      begins: true,
      below: false,
      page: 0,
    });
  });

test("WEB-E2E-177 many waiting messages leave a phone its page, and each can be reached", async ({
  page,
}) => {
  test.setTimeout(120_000);
  await page.setViewportSize({ width: 320, height: 700 });
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.fill(HOLD);
  await input.press("Enter");
  await expect(
    page.getByRole("button", { name: "Stop", exact: true }),
  ).toBeVisible();
  const items = page.locator(".composer-held > li");
  for (let count = 1; count <= 8; count += 1) {
    await input.fill(`Also this, number ${count}.`);
    await input.press("Enter");
    await expect(items).toHaveCount(count);
  }
  await expect(page.getByLabel("Run status")).toBeInViewport({ ratio: 1 });
  await expect(input).toBeInViewport({ ratio: 1 });
  const transcript = page.locator(".transcript-scroll");
  expect(
    (await transcript.boundingBox())?.height ?? 0,
    "the transcript keeps room",
  ).toBeGreaterThan(150);
  for (const item of [items.first(), items.last()]) {
    const remove = item.getByRole("button", { name: /^Remove: / });
    await remove.focus();
    await expect(remove).toBeInViewport({ ratio: 1 });
  }
});

// A short screen, or the keyboard open over it: the box and Stop stay, and what waits scrolls in its own place.
for (const [count, height] of [
  [5, 560],
  [1, 350],
] as const)
  test(`WEB-E2E-177 ${count} waiting in Tamil leave the box and Stop on a ${height} px screen`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 320, height: 700 });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    const input = page.locator(".composer-input");
    const stop = page.locator(".composer-row button").last();
    await input.fill(HOLD);
    await input.press("Enter");
    await expect(stop).toHaveAccessibleName("Stop");
    const items = page.locator(".composer-held > li");
    for (let sent = 1; sent <= count; sent += 1) {
      await input.fill(`${TEXT} Number ${sent}.`);
      await input.press("Enter");
      await expect(items).toHaveCount(sent);
    }
    await page.setViewportSize({ width: 320, height });
    await page.evaluate(() =>
      localStorage.setItem("tensorquay-language", "ta"),
    );
    await page.goto(url);
    await expect(page.locator("html")).toHaveAttribute("lang", "ta");
    await expect(items).toHaveCount(count);

    const list = page.locator(".composer-held");
    const lastButton = items.last().getByRole("button").last();
    const shown = async (when: string) => {
      await expect(input, when).toBeInViewport({ ratio: 1 });
      await expect(stop, when).toBeInViewport({ ratio: 1 });
    };
    await shown("as it opens");
    await list.hover();
    await page.mouse.wheel(0, 3000);
    await expect(lastButton).toBeInViewport({ ratio: 1 });
    await shown("scrolled");
    await page.mouse.wheel(0, -3000);
    await expect(lastButton).not.toBeInViewport({ ratio: 1 });
    // From the box back: + comes first, then the block's Stop and send now (under the messages on a phone), then the
    // last waiting message's ✕.
    await input.focus();
    await page.keyboard.press("Shift+Tab");
    await page.keyboard.press("Shift+Tab");
    await expect(page.getByRole("button", { name: /^நிறுத்தி/ })).toBeFocused();
    await page.keyboard.press("Shift+Tab");
    await expect(lastButton).toBeFocused();
    await expect(lastButton).toBeInViewport({ ratio: 1 });
    await shown("by keyboard");
  });

// The person sees each message join the list; out of sight, it would look lost and be sent again.
for (const [width, height, count] of [
  [320, 560, 6],
  [1280, 800, 9],
] as const)
  test(`WEB-E2E-177 each of ${count} messages is in view after its send at ${width} px`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill(HOLD);
    await input.press("Enter");
    const stop = page.getByRole("button", { name: "Stop", exact: true });
    await expect(stop).toBeVisible();
    const list = page.locator(".composer-held");
    const items = list.locator("> li");
    for (let sent = 1; sent <= count; sent += 1) {
      await input.fill(`Also this, number ${sent}.`);
      await input.press("Enter");
      await expect(items).toHaveCount(sent);
      await expect
        .soft(items.last().getByText(`number ${sent}.`), `message ${sent}`)
        .toBeInViewport({ ratio: 1 });
      await expect(stop).toBeInViewport({ ratio: 1 });
    }
    // Opened again, the page shows the list from its start, as it shows any list.
    await page.reload();
    await expect(items).toHaveCount(count);
    await expect(items.first()).toBeInViewport({ ratio: 1 });
    // Read from its start, it still goes to what the person sends.
    expect(await list.evaluate((box) => box.scrollTop)).toBe(0);
    await input.fill("And one more.");
    await input.press("Enter");
    await expect(items).toHaveCount(count + 1);
    await expect
      .soft(items.last().getByText("And one more."))
      .toBeInViewport({ ratio: 1 });
  });

// The block's code comes on its own (WEB-U-681). On a slow line it comes after the messages it shows, and the next one
// the person sent then stayed out of sight below (22 Dec 2026).
test("WEB-E2E-177 a message sent after the page opened again is in view, though the block's code came last", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1280, height: 800 });
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  await input.fill(HOLD);
  await input.press("Enter");
  await expect(
    page.getByRole("button", { name: "Stop", exact: true }),
  ).toBeVisible();
  const items = page.locator(".composer-held > li");
  for (let sent = 1; sent <= 9; sent += 1) {
    await input.fill(`Also this, number ${sent}.`);
    await input.press("Enter");
    await expect(items).toHaveCount(sent);
  }

  // The page opens again; the block's code alone is held until the page knows the nine messages.
  let release = () => {};
  const released = new Promise<void>((resolve) => {
    release = resolve;
  });
  let held = 0;
  await page.route(/\/_next\/static\/chunks\/.*\.js/, async (route) => {
    const answer = await route.fetch();
    const body = await answer.text();
    if (/className:"composer-held"/.test(body)) {
      held += 1;
      await released;
    }
    await route.fulfill({ response: answer, body });
  });
  // Read to its end by the new page: the reload, or the page asking anew, may cut an answer off.
  let reopened = false;
  page.once("framenavigated", () => {
    reopened = true;
  });
  const known = page.waitForEvent(
    "requestfinished",
    (request) => reopened && request.url().endsWith("/messages/queued"),
  );
  await page.reload({ waitUntil: "domcontentloaded" });
  await known;
  await expect(
    page.getByRole("button", { name: "Stop", exact: true }),
  ).toBeVisible();
  await expect.poll(() => held).toBe(1);
  await expect(items).toHaveCount(0);
  // Two frames, so the page has drawn what it knows by now.
  await page.evaluate(
    () =>
      new Promise((drawn) =>
        requestAnimationFrame(() => requestAnimationFrame(drawn)),
      ),
  );
  release();
  await expect(items).toHaveCount(9);
  await expect(items.first()).toBeInViewport({ ratio: 1 });

  await input.fill("And one more.");
  await input.press("Enter");
  await expect(items).toHaveCount(10);
  await expect(items.last().getByText("And one more.")).toBeInViewport({
    ratio: 1,
  });
});

test.describe("by touch", () => {
  test.use({ hasTouch: true, isMobile: true });
  test("WEB-E2E-177 a waiting message's ✕ and Stop and send now are at least 44 px high", async ({
    page,
  }) => {
    await page.setViewportSize({ width: 320, height: 700 });
    await signIn(page);
    const url = await createConversation(page);
    await page.goto(url);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    for (const text of [HOLD, TEXT]) {
      await input.fill(text);
      await page.getByRole("button", { name: /^Send/ }).first().tap();
      if (text === HOLD)
        await expect(
          page.getByRole("button", { name: "Stop", exact: true }),
        ).toBeVisible();
    }
    await expect(page.locator(".composer-held > li")).toHaveCount(1);
    for (const language of ["en", "ta", "fr"]) {
      await inLanguage(page, language, url);
      expect
        .soft((await line(page)).touch, language)
        .toBeGreaterThanOrEqual(44);
      expect.soft((await stopUnder(page)).high, language).toBe(true);
    }
  });
});
