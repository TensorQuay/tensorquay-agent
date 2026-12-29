import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

// WEB-E2E-373: Chinese, Japanese and Korean are typed through an input method: letters first, then Enter or Esc for the
// input method itself, to take the characters or to give them up. Those two keys are never the page's: nothing is sent,
// saved, opened or closed by them. With Chromium's own composition, as an input method makes one.

/** An input method over the page's focused field. */
async function inputMethod(page: Page) {
  const cdp = await page.context().newCDPSession(page);
  const key = async (name: string) => {
    const press = { key: name, code: name, windowsVirtualKeyCode: 229 };
    await cdp.send("Input.dispatchKeyEvent", { type: "rawKeyDown", ...press });
    await cdp.send("Input.dispatchKeyEvent", { type: "keyUp", ...press });
  };
  return {
    letters: (text: string) =>
      cdp.send("Input.imeSetComposition", {
        text,
        selectionStart: text.length,
        selectionEnd: text.length,
      }),
    key,
    /** Safari ends the composition first and tells the page of the Enter afterwards, no longer as composing. */
    late: (name: string) =>
      page.evaluate((key) => {
        document.activeElement?.dispatchEvent(
          new KeyboardEvent("keydown", {
            key,
            keyCode: 229,
            bubbles: true,
            cancelable: true,
          }),
        );
      }, name),
    takes: (text: string) => cdp.send("Input.insertText", { text }),
  };
}

test("WEB-E2E-373 the message box: Enter for the input method sends nothing", async ({
  page,
}) => {
  await signIn(page);
  await page.goto(await createConversation(page));
  const box = page.getByRole("textbox", { name: "Message", exact: true });
  const sent = page.getByRole("article", { name: "Your message" });
  await box.focus();
  const ime = await inputMethod(page);
  await ime.letters("beijing");
  await expect(box).toHaveValue("beijing");
  await ime.key("Enter");
  await expect(box).toHaveValue("beijing");
  await ime.takes("北京");
  await expect(box).toHaveValue("北京");
  await ime.late("Enter");
  await page.waitForTimeout(500);
  await expect(box).toHaveValue("北京");
  await expect(sent).toHaveCount(0);
  await page.keyboard.press("Enter");
  await expect(sent).toHaveCount(1);
  await expect(sent).toContainText("北京");
});

test("WEB-E2E-373 a task's name: Enter and Esc for the input method keep the field open", async ({
  page,
}) => {
  await signIn(page);
  await page.goto(await createConversation(page));
  await page
    .getByRole("region", { name: "Task header" })
    .getByRole("heading")
    .click();
  const field = page.getByRole("textbox", { name: "Task title" });
  await expect(field).toBeFocused();
  await page.keyboard.press("ControlOrMeta+A");
  const ime = await inputMethod(page);
  await ime.letters("beijing");
  await ime.key("Enter");
  await ime.key("Escape");
  await page.waitForTimeout(500);
  await expect(field).toHaveValue("beijing");
  await ime.takes("北京");
  await ime.late("Enter");
  await page.waitForTimeout(500);
  await expect(field).toHaveValue("北京");
  await page.keyboard.press("Enter");
  await expect(field).toHaveCount(0);
  await expect(page).toHaveTitle(/^北京/);
});

test("WEB-E2E-373 the search for a task: Enter and Esc for the input method open and close nothing", async ({
  page,
}) => {
  await signIn(page);
  for (let n = 0; n < 9; n += 1) await createConversation(page);
  await page.goto("/");
  await page.keyboard.press("Control+k");
  const search = page.getByRole("dialog", { name: "Search tasks" });
  const box = search.getByRole("searchbox", { name: "Search tasks" });
  await expect(box).toBeFocused();
  const ime = await inputMethod(page);
  await ime.letters("beijing");
  await expect(search.getByRole("link").first()).toBeVisible();
  await ime.key("Enter");
  await page.waitForTimeout(500);
  await expect(box).toHaveValue("beijing");
  await ime.takes("北京");
  await ime.late("Enter");
  await page.waitForTimeout(500);
  await expect(box).toHaveValue("北京");
  // Chromium empties a search field by itself on Esc; the search stays open.
  await ime.letters("nan");
  await ime.key("Escape");
  await page.waitForTimeout(500);
  await expect(box).toBeFocused();
  await box.fill("review");
  await expect(search.getByRole("link").first()).toBeVisible();
  await page.keyboard.press("Enter");
  await expect(search).toHaveCount(0);
});
