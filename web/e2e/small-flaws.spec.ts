import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

/** Where a lost environment's sentence stands, what marks it, and what the header itself shows. */
async function told(page: Page) {
  return page.locator(".environment-status").evaluate((line) => {
    const bar = document.querySelector(".conversation-bar")!;
    const shown = bar.querySelector<HTMLElement>(
      '.conversation-status > [role="group"]',
    )!;
    const { left, right, top, bottom } = line.getBoundingClientRect();
    return {
      inHeader: bar.contains(line),
      whole:
        line.scrollWidth <= line.clientWidth + 1 &&
        left >= 0 &&
        right <= innerWidth &&
        top >= bar.getBoundingClientRect().bottom &&
        bottom <= innerHeight,
      dot: /·/.test(getComputedStyle(line, "::before").content),
      word: shown.innerText.trim() !== "" || Boolean(shown.dataset.short),
    };
  });
}

// WEB-E2E-178: the flaws the pictures of 18.5.1 showed.
test("WEB-E2E-178 a lost environment's sentence stands whole on the page, with no stray dot", async ({
  page,
}) => {
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  const path = await createConversation(page);
  await page.goto(path);
  const input = page.getByRole("textbox", { name: "Message", exact: true });
  const status = page.getByLabel("Run status");
  const lost = async () => {
    const response = await page.request.post(
      `/api/v1/conversations/${path.split("/").at(-1)}/_fixture/recovery`,
      { data: { state: "failed", losses: 5, retry_in_secs: null } },
    );
    expect(response.status()).toBe(200);
    await expect(page.locator(".environment-status")).toContainText(
      "Environment stopped 5 times",
    );
  };
  await input.fill("Review the workspace");
  await input.press("Enter");
  await expect(status).toHaveText(/^Done/, { timeout: 30_000 });
  await lost();
  const right = { inHeader: false, whole: true, dot: false };
  expect(await told(page), "after Done").toMatchObject(right);
  await input.fill("Wait for cancellation");
  await input.press("Enter");
  await page.getByRole("button", { name: "Stop", exact: true }).click();
  await expect(status).toHaveText(/^Stopped/, { timeout: 30_000 });
  await lost();
  expect(await told(page), "after Stopped").toEqual({ ...right, word: true });
});

// A second window has the task open when its start fails, so it hears of it live: the sender's own window says
// "Not sent" at the message. Opened again, one of the two still tells it: the red text, or the header without it.
for (const width of [320, 1440])
  test(`WEB-E2E-178 a failed start is told once, apart from the transcript, at ${width} px`, async ({
    page,
    context,
  }) => {
    await signIn(page);
    const path = await createConversation(page);
    await page.goto(path);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill("Review the workspace");
    await input.press("Enter");
    await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
      timeout: 30_000,
    });
    const other = await context.newPage();
    await other.setViewportSize({ width, height: 800 });
    await other.goto(path);
    await expect(other.getByText("No files changed")).toBeVisible();
    await input.fill("Fail before starting");
    await input.press("Enter");
    // On the message's own card, the one place it stands in (WEB-U-637), with no line above the conversation.
    const told = other
      .getByText("The agent stopped while starting.")
      .and(other.locator(".user-message p"));
    await expect(told).toBeVisible();
    await expect(
      other.locator(".conversation-page > .error-message"),
    ).toHaveCount(0);
    const sentence = other.getByText("The environment could not start");
    await expect(sentence).toHaveCount(0);
    await other.reload();
    await expect(other.getByText("No files changed")).toBeVisible();
    await expect
      .poll(async () => (await sentence.count()) + (await told.count()))
      .toBe(1);
  });

test("WEB-E2E-178 a private task's details stay inside their card on a phone", async ({
  page,
}) => {
  await page.setViewportSize({ width: 320, height: 800 });
  await signIn(page);
  await page.goto("/settings/people");
  await page
    .getByRole("row", { name: /colleague@example\.invalid/ })
    .getByRole("link", { name: "2 tasks" })
    .click();
  await page
    .getByRole("table", { name: "Tasks of colleague@example.invalid" })
    .getByRole("link")
    .first()
    .click();
  const details = page.locator(".detail-list");
  await expect(details).toBeVisible();
  const past = () =>
    details.evaluate((list) => {
      const edge = list.getBoundingClientRect().right + 0.5;
      return [...list.querySelectorAll("dt, dd")]
        .filter((item) => {
          const words = document.createRange();
          words.selectNodeContents(item);
          return [...words.getClientRects()].some((box) => box.right > edge);
        })
        .map((item) => item.textContent);
    });
  expect(await past()).toEqual([]);
  // An address longer than the card wraps in it.
  await details
    .locator("dd")
    .first()
    .evaluate((value) => {
      value.textContent = `${"anextraordinarilylongname".repeat(4)}@example.invalid`;
    });
  expect(await past()).toEqual([]);
  // Nor is a word broken, of a label or a value: each is one line here, in the longest languages too.
  for (const language of ["en", "fr", "ta"]) {
    await page.evaluate(
      (code) => localStorage.setItem("tensorquay-language", code),
      language,
    );
    await page.reload();
    await expect(page.locator("html")).toHaveAttribute("lang", language);
    await expect(details).toBeVisible();
    const broken = await details.evaluate((list) =>
      [...list.querySelectorAll("dt, dd")]
        .filter((item) => {
          const words = document.createRange();
          words.selectNodeContents(item);
          const tops = [...words.getClientRects()].map((box) =>
            Math.round(box.top),
          );
          return new Set(tops).size > 1;
        })
        .map((item) => item.textContent),
    );
    expect(broken, `on more than one line in ${language}`).toEqual([]);
  }
});
