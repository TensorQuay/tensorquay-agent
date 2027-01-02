import { HOLD } from "./front/stream.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// The waiting block (design note waiting-messages, the Product Owner's approved mock-up of 18 Dec 2026), on the fake
// front: messages sent while the agent works stand in one "Waiting to send" block over the message box, said once; ✕
// removes one; a click puts one back in the box to edit, and it keeps waiting until the edit is sent; Stop and send now
// stops the run, and the waiting messages go at once as one turn, joined by a blank line.

const NARRATION = "I’ll check the project files.";

/** The message box, by its place: its name is in the page's language. */
const box = (page: Page) => page.locator(".composer-input");
const block = (page: Page) =>
  page.getByRole("region", { name: "Waiting to send" });
const waiting = (page: Page) =>
  page.getByRole("list", { name: "Messages waiting for the agent" });
const lastTurn = (page: Page) =>
  page.getByRole("article", { name: "Your message" }).last();

/** A task whose run is held after its narration (HOLD), so what is sent meanwhile waits. */
async function working(page: Page) {
  await signIn(page);
  const url = await createConversation(page);
  await page.goto(url);
  await box(page).fill(HOLD);
  await box(page).press("Enter");
  await expect(page.getByText(NARRATION)).toBeVisible();
  return url;
}
async function wait(page: Page, text: string) {
  await box(page).fill(text);
  await box(page).press("Enter");
  await expect(waiting(page)).toContainText(text);
}
/** The held run goes on to its end, as the fixture lets it (fixture-resume). */
async function finish(page: Page) {
  const task = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  expect(
    (
      await page.request.post(`/api/v1/conversations/${task}/fixture-resume`)
    ).status(),
  ).toBe(204);
}
/** A turn's words as the agent got them: the person's message card's own text. */
const said = (page: Page) =>
  lastTurn(page).locator(".message-text").innerText();

for (const colorScheme of ["light", "dark"] as const)
  test(`WEB-E2E-196 one block, ✕, edit and Stop and send now at 1440 ${colorScheme}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width: 1440, height: 900 });
    await page.emulateMedia({ colorScheme });
    await working(page);
    await wait(page, "First message.");
    // The second carries a file.
    await page.getByLabel("Choose files to attach").setInputFiles([
      {
        name: "notes.txt",
        mimeType: "text/plain",
        buffer: Buffer.from("the notes\n"),
      },
    ]);
    await expect(
      page.getByRole("list", { name: "Attached files" }).getByRole("listitem"),
    ).toHaveAttribute("data-status", "done");
    await wait(page, "Second, with a file.");
    await wait(page, "Third.");

    // Said once: what waits, and that it goes as one message.
    await expect(block(page)).toContainText(
      "Waiting to send · goes to the agent as one message when it finishes",
    );
    await expect(
      page.getByText("Waiting to send", { exact: true }),
    ).toHaveCount(1);
    await expect(waiting(page).getByRole("listitem")).toHaveText([
      "First message.",
      "Second, with a file.",
      "Third.",
    ]);
    await expect(
      page.getByRole("button", { name: "Stop and send now" }),
    ).toHaveCount(1);
    await page.screenshot({
      path: test.info().outputPath(`waiting-block-1440-${colorScheme}.png`),
    });

    // ✕ on the first: it goes, and the agent never gets it.
    await waiting(page)
      .getByRole("button", { name: "Remove: First message." })
      .click();
    await expect(waiting(page).getByRole("listitem")).toHaveText([
      "Second, with a file.",
      "Third.",
    ]);

    // A click on the second puts it in the box with its file; it waits, marked, until the edit is sent.
    await waiting(page)
      .getByRole("button", { name: "Edit: Second, with a file." })
      .click();
    await expect(box(page)).toHaveValue("Second, with a file.");
    await expect(box(page)).toBeFocused();
    await expect(
      page.getByRole("list", { name: "Attached files" }).getByRole("listitem"),
    ).toContainText("notes.txt");
    await expect(
      waiting(page).getByRole("listitem").filter({ hasText: "Being edited" }),
    ).toHaveCount(1);
    await box(page).fill("Second, edited, with its file.");
    await box(page).press("Enter");
    // Sent again, it waits at the end.
    await expect(waiting(page).getByRole("listitem")).toHaveText([
      "Third.",
      "Second, edited, with its file.",
    ]);

    // Stop and send now: the run stops, the line says so, and the next turn is the waiting ones joined.
    await page.getByRole("button", { name: "Stop and send now" }).click();
    await expect(
      page.getByText(
        "Stopped the agent and sent your waiting messages as one. What it had done is kept.",
      ),
    ).toBeVisible();
    await expect(block(page)).toHaveCount(0);
    await expect(lastTurn(page)).toContainText("Third.");
    expect(await said(page)).toBe("Third.\n\nSecond, edited, with its file.");
    await expect(lastTurn(page)).toContainText("notes.txt");
    await expect(page.getByText("First message.")).toHaveCount(0);
    // The stopped run's work is kept, in its own turn: the next run may have begun with the same words already.
    await expect(
      page
        .getByRole("article", { name: "Turn", exact: true })
        .first()
        .getByText(NARRATION),
    ).toBeVisible();
    await page.screenshot({
      path: test
        .info()
        .outputPath(`waiting-block-sent-1440-${colorScheme}.png`),
    });
  });

test("WEB-E2E-196 every control of the block by keyboard alone", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await working(page);
  await wait(page, "First message.");
  await wait(page, "Second message.");
  const stop = page.getByRole("button", { name: "Stop and send now" });
  const removeFirst = page.getByRole("button", {
    name: "Remove: First message.",
  });
  const editSecond = page.getByRole("button", {
    name: "Edit: Second message.",
  });
  // Tab order runs through the block before the box: each message's edit then its ✕, then Stop and send now.
  await box(page).focus();
  const reached: string[] = [];
  for (let step = 0; step < 8; step += 1) {
    await page.keyboard.press("Shift+Tab");
    reached.push(
      await page.evaluate(
        () =>
          document.activeElement?.getAttribute("aria-label") ??
          document.activeElement?.textContent ??
          "",
      ),
    );
  }
  for (const name of [
    "Stop and send now",
    "Remove: First message.",
    "Edit: First message.",
    "Remove: Second message.",
    "Edit: Second message.",
  ])
    expect(reached, name).toContain(name);

  // Space on ✕ removes; Enter on a message edits it.
  await removeFirst.focus();
  await page.keyboard.press("Space");
  await expect(waiting(page).getByRole("listitem")).toHaveText([
    "Second message.",
  ]);
  await editSecond.focus();
  await page.keyboard.press("Enter");
  await expect(box(page)).toHaveValue("Second message.");
  await expect(box(page)).toBeFocused();
  await box(page).fill("");
  // Enter on Stop and send now sends it at once.
  await stop.focus();
  await page.keyboard.press("Enter");
  await expect(lastTurn(page)).toHaveText("Second message.");
});

test.describe("WEB-E2E-197 the waiting block on a phone", () => {
  test.use({ hasTouch: true, isMobile: true });
  const LONG =
    "Also list the tests, tell me which of them are slow, why each one is, and what it would take to make every one of them faster.";
  for (const [width, height, language] of [
    [390, 844, "en"],
    [360, 740, "en"],
    [360, 740, "ta"],
  ] as const)
    test(`at ${width}x${height} in ${language}`, async ({ page }) => {
      test.setTimeout(90_000);
      await page.setViewportSize({ width, height });
      const url = await working(page);
      for (let count = 1; count <= 8; count += 1)
        await wait(page, `${LONG} Number ${count}.`);
      await page.evaluate(
        (code) => localStorage.setItem("tensorquay-language", code),
        language,
      );
      await page.goto(url);
      await expect(page.locator("html")).toHaveAttribute("lang", language);
      await expect(page.locator(".composer-held > li")).toHaveCount(8);

      const measured = await page.locator(".waiting-block").evaluate((one) => {
        const stop = one
          .querySelector(".waiting-stop")!
          .getBoundingClientRect();
        const list = one
          .querySelector(".composer-held")!
          .getBoundingClientRect();
        const grid = one
          .querySelector(".waiting-grid")!
          .getBoundingClientRect();
        const sizes = [
          ...one.querySelectorAll(".waiting-edit, .waiting-remove"),
        ].map((control) => control.getBoundingClientRect());
        return {
          under: stop.top >= list.bottom - 0.5,
          whole: Math.abs(stop.width - grid.width) < 1,
          stopHigh: stop.height >= 44,
          high: sizes.every((size) => size.height >= 44),
          wide: sizes.every((size) => size.width >= 44),
          page: document.documentElement.scrollWidth - innerWidth,
        };
      });
      expect(measured).toEqual({
        under: true,
        whole: true,
        stopHigh: true,
        high: true,
        wide: true,
        page: 0,
      });
      // Many long messages: the box and Stop stay in view, and every message can be reached.
      await expect(box(page)).toBeInViewport({ ratio: 1 });
      await expect(page.locator(".composer-row button").last()).toBeInViewport({
        ratio: 1,
      });
      const items = page.locator(".composer-held > li");
      for (const item of [items.first(), items.last()]) {
        const remove = item.getByRole("button").last();
        await remove.focus();
        await expect(remove).toBeInViewport({ ratio: 1 });
      }
      await page.screenshot({
        path: test
          .info()
          .outputPath(`waiting-block-${width}x${height}-${language}.png`),
      });
    });
});

test.describe("WEB-E2E-199 an edit left or overtaken loses no message and sends nothing twice", () => {
  test("an edit left by a reload: the message still waits, unmarked, and goes as written", async ({
    page,
  }) => {
    await working(page);
    await wait(page, "Also list the tests.");
    await waiting(page)
      .getByRole("button", { name: "Edit: Also list the tests." })
      .click();
    await box(page).fill("Also list the slow tests.");
    await page.reload();
    await expect(waiting(page).getByRole("listitem")).toHaveText([
      "Also list the tests.",
    ]);
    await expect(page.getByText("Being edited")).toHaveCount(0);
    // Typed words are never thrown away: the edit's stay in the box as an ordinary draft (decided on 21 Dec 2026).
    await expect(box(page)).toHaveValue("Also list the slow tests.");
    await finish(page);
    await expect(lastTurn(page)).toHaveText("Also list the tests.");
    await expect(
      page
        .getByRole("article", { name: "Your message" })
        .filter({ hasText: "Also list the slow tests." }),
    ).toHaveCount(0);
    await expect(page.getByText("Being edited")).toHaveCount(0);
  });

  test("an edit overtaken by the agent: the first version goes, and the edit only when sent again", async ({
    page,
  }) => {
    await working(page);
    await wait(page, "Also list the tests.");
    await waiting(page)
      .getByRole("button", { name: "Edit: Also list the tests." })
      .click();
    await box(page).fill("Also list the slow tests.");
    // The run ends before the edit is sent: the message goes as written.
    await finish(page);
    await expect(lastTurn(page)).toHaveText("Also list the tests.");
    await expect(block(page)).toHaveCount(0);
    await expect(box(page)).toHaveValue("Also list the slow tests.");
    // Sending the edit says the agent already got the first version, and sends nothing.
    await box(page).press("Enter");
    await expect(
      page.getByText(
        "The agent already got the first version. Send this as a new message, or leave it.",
      ),
    ).toBeVisible();
    await expect(box(page)).toHaveValue("Also list the slow tests.");
    // Sent again, it is a new message, which the agent gets once.
    await box(page).press("Enter");
    await expect(
      page
        .getByRole("article", { name: "Your message" })
        .filter({ hasText: "Also list the slow tests." }),
    ).toHaveCount(1, { timeout: 30_000 });
    await expect(
      page
        .getByRole("article", { name: "Your message" })
        .filter({ hasText: /^Also list the tests\.$/ }),
    ).toHaveCount(1);
  });
});

// WEB-E2E-370: a waiting message that came with files is changed: its files come back as chips, one is taken away, one is
// added, and the agent gets the new words with exactly the files that were left, once.
test("WEB-E2E-370 a waiting message with files is changed, its files with it", async ({
  page,
}) => {
  await working(page);
  const file = (name: string) => ({
    name,
    mimeType: "text/plain",
    buffer: Buffer.from(`${name}\n`),
  });
  const choose = page.getByLabel("Choose files to attach");
  const chips = page
    .getByRole("form", { name: "Message composer" })
    .getByRole("list", { name: "Attached files" });
  await choose.setInputFiles([file("prices.txt"), file("old.txt")]);
  await expect(chips.locator('[data-status="done"]')).toHaveCount(2);
  await wait(page, "Read both files.");
  await expect(chips).toHaveCount(0);

  await waiting(page)
    .getByRole("button", { name: /^Edit: Read both files\./ })
    .click();
  await expect(box(page)).toHaveValue("Read both files.");
  await expect(chips.getByRole("listitem")).toHaveCount(2);
  await chips
    .getByRole("listitem")
    .filter({ hasText: "old.txt" })
    .getByRole("button", { name: /^Remove/ })
    .click();
  await choose.setInputFiles([file("new.txt")]);
  await expect(chips.locator('[data-status="done"]')).toHaveCount(2);
  await box(page).fill("Read the prices and the new file.");
  await box(page).press("Enter");
  await expect(waiting(page).getByRole("listitem")).toHaveCount(1);
  await expect(waiting(page)).toContainText(
    "Read the prices and the new file.",
  );

  await finish(page);
  await expect(lastTurn(page)).toContainText(
    "Read the prices and the new file.",
  );
  await expect(lastTurn(page)).toContainText("prices.txt");
  await expect(lastTurn(page)).toContainText("new.txt");
  await expect(lastTurn(page)).not.toContainText("old.txt");
  await expect(
    page
      .getByRole("article", { name: "Your message" })
      .filter({ hasText: "Read both files." }),
  ).toHaveCount(0);
  await expect(chips).toHaveCount(0);
  await expect(box(page)).toHaveValue("");
});
