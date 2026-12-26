import type { Page } from "@playwright/test";

import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { openFilesPanel } from "./files-panel";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const REASON =
  "You can no longer edit this workspace, so this task can't run here. Ask the workspace's owner for Can edit.";

/** The owner of the task's workspace takes "Can edit" back from its person, or gives it again. */
async function share(page: Page, lost: boolean) {
  const id = new URL(page.url()).pathname.split("/").at(-1) ?? "";
  expect(
    await page.evaluate(
      async ([task, gone]) =>
        (
          await fetch(`/api/v1/conversations/${task}/_fixture/share`, {
            method: "POST",
            headers: { "content-type": "application/json" },
            body: JSON.stringify({ lost: gone }),
          })
        ).status,
      [id, lost] as const,
    ),
  ).toBe(200);
}

// WEB-E2E-187 (backs GW-I-461): a person whose "Can edit" was taken back reads why their task can't run, above the
// message box, until the workspace is shared with them again.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
  [320, 700],
] as const)
  test(`WEB-E2E-187 a task that can't run says why ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await page.goto(await createConversation(page));
    const form = page.getByRole("form", { name: "Message composer" });
    const input = form.getByRole("textbox", { name: "Message" });
    // The one above the message box; a message that wasn't sent says the same under itself.
    const reason = page
      .locator(".conversation-page > .composer-reason")
      .filter({ hasText: REASON });
    const yours = page.getByRole("article", { name: "Your message" });
    await expect(input).toBeVisible();
    await expect(reason).toHaveCount(0);

    // Taken back while the page is open: the message isn't sent, and the page says why.
    await share(page, true);
    await input.fill("Add the new chairs");
    await form.getByRole("button", { name: "Send" }).click();
    await expect(reason).toBeVisible();
    // The text is back in the box, to send again; the card says why and doesn't repeat it (WEB-U-781).
    await expect(input).toHaveValue("Add the new chairs");
    await expect(yours.last()).toContainText(`Not sent. ${REASON}`);
    await expect(yours.last()).not.toContainText("Add the new chairs");
    await capture(page, `cannot-run-refused-${width}`);

    // Opened again later, with nothing sent: it still says so, between the messages and the box.
    await page.reload();
    await expect(reason).toBeVisible();
    const [line, box] = [await reason.boundingBox(), await form.boundingBox()];
    if (!line || !box) throw new Error("nothing to measure");
    expect(line.y + line.height).toBeLessThanOrEqual(box.y);
    expect(line.x).toBeGreaterThanOrEqual(0);
    expect(line.x + line.width).toBeLessThanOrEqual(width);
    // Its words start at the box's edge.
    const [words, edge] = await Promise.all([
      reason.evaluate(
        (item) =>
          item.getBoundingClientRect().left +
          parseFloat(getComputedStyle(item).paddingLeft),
      ),
      form
        .locator(".composer-card")
        .evaluate((card) => card.getBoundingClientRect().left),
    ]);
    expect(Math.abs(words - edge)).toBeLessThanOrEqual(1);
    await capture(page, `cannot-run-open-${width}`);
    expect(await axeViolations(page)).toEqual([]);

    // The longest words, in Tamil, stay inside the page too.
    if (width === 320) {
      await page.evaluate(() =>
        localStorage.setItem("tensorquay-language", "ta"),
      );
      await page.reload();
      await expect(
        page.locator(".conversation-page > .composer-reason"),
      ).toBeVisible();
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth - window.innerWidth,
        ),
      ).toBeLessThanOrEqual(0);
      await capture(page, "cannot-run-tamil-320");
      await page.evaluate(() => localStorage.removeItem("tensorquay-language"));
      await page.reload();
      await expect(reason).toBeVisible();
    }

    // Shared again: the next message goes, and the sentence with it.
    await share(page, false);
    await input.fill("Add the new chairs");
    await form.getByRole("button", { name: "Send" }).click();
    await expect(reason).toHaveCount(0);
    await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
      timeout: 30_000,
    });
  });

// WEB-E2E-187: the files of a workspace nobody who can edit it is working in, and of one the person lost.
test("WEB-E2E-187 the files page says why it shows nothing", async ({
  page,
}) => {
  await page.emulateMedia({ reducedMotion: "reduce" });
  await signIn(page);
  await page.goto(await createConversation(page));
  let code: [number, string] | null = [409, "workspace_editor_needed"];
  await page.route(/\/api\/v1\/conversations\/[^/]+\/files(\?|$)/, (route) =>
    code
      ? route.fulfill({
          status: code[0],
          contentType: "application/json",
          body: JSON.stringify({
            error: {
              code: code[1],
              message: "No.",
              retryable: false,
            },
          }),
        })
      : route.fallback(),
  );
  await openFilesPanel(page);
  const state = page.locator(".files-state");
  await expect(state).toContainText(
    "These files can be shown only while someone who can edit the workspace is working in it. Try again later.",
  );
  await capture(page, "files-needs-editor-1280");
  expect(await axeViolations(page)).toEqual([]);
  code = null;
  await state.getByRole("button", { name: "Try again" }).click();
  await expect(
    page.getByText("These files can be shown only while"),
  ).toHaveCount(0);

  code = [403, "forbidden"];
  await page.reload();
  if ((await state.count()) === 0) await openFilesPanel(page);
  await expect(state).toContainText(
    "You no longer have access to this workspace's files.",
  );
  await expect(state.getByRole("button")).toHaveCount(0);
  await capture(page, "files-no-access-1280");
});
