import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const model = {
  name: "local",
  model: "local-model",
  protocol: "openai_responses",
  display_name: "Local model",
  description: null,
  verified: true,
  context_window: 32768,
  vision: false,
  native_tools: true,
  reasoning: null,
  runs_on: { where: "this_computer", provider: null },
};
/** The first bytes of an OGG file: the page goes by the name, and the fake front stores what it gets. */
const VOICE = {
  name: "voice.ogg",
  mimeType: "audio/ogg",
  buffer: Buffer.from("OggS"),
};

// WEB-E2E-252 (backs WEB-U-770, WEB-U-771): a voice file on a model that isn't set to hear is said before it is sent, and
// an administrator is led to the switch; the text and the file stay in the box, and the line goes once the switch is on.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-252 a voice file and a model that can't hear ${width}`, async ({
    page,
    context,
  }) => {
    let hearing = false;
    await context.route("**/api/v1/models", (request) =>
      request.fulfill({
        json: { items: [hearing ? { ...model, hearing } : model] },
      }),
    );
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await page.goto(await createConversation(page));
    const form = page.getByRole("form", { name: "Message composer" });
    await form
      .getByRole("textbox", { name: "Message" })
      .fill("What is said in this voice message?");
    await page.getByLabel("Choose files to attach").setInputFiles([VOICE]);
    const line = form.getByText("Local model isn't set to hear sound.");
    await expect(line).toBeVisible();
    // The way to the switch reads as a link, with room to hit: a picture showed it as plain words.
    const link = form.getByRole("link", {
      name: /^Open the settings of Local model/,
    });
    await expect(link).toHaveCSS("text-decoration-line", "underline");
    expect((await link.boundingBox())?.height).toBeGreaterThanOrEqual(24);
    // Said, never forbidden: the agent may still work with the file.
    await expect(form.getByRole("button", { name: "Send" })).toBeEnabled();
    const overflow = await page.evaluate(
      () =>
        document.documentElement.scrollWidth -
        document.documentElement.clientWidth,
    );
    expect(overflow).toBe(0);
    await capture(page, `sound-not-set-${width}`);
    expect(await axeViolations(page)).toEqual([]);

    const opened = context.waitForEvent("page");
    await link.click();
    const settings = await opened;
    await settings.setViewportSize({ width, height });
    const box = settings.getByRole("checkbox", { name: "This model can hear" });
    await expect(box).toBeFocused();
    await expect(box).toBeInViewport();
    await expect(box).not.toBeChecked();
    await capture(settings, `sound-switch-${width}`);
    await box.check();
    const saved = settings.waitForRequest(
      (request) =>
        request.method() === "PUT" && request.url().endsWith("/routes/local"),
    );
    await settings.getByRole("button", { name: "Save", exact: true }).click();
    expect((await saved).postDataJSON()).toMatchObject({ hearing: true });
    hearing = true;
    await settings.close();

    await page.bringToFront();
    // Headless Chromium keeps every tab visible, so the event a real switch of tabs sends is sent here.
    await page.evaluate(() =>
      document.dispatchEvent(new Event("visibilitychange", { bubbles: true })),
    );
    await expect(line).toHaveCount(0);
    await expect(
      form.getByRole("list", { name: "Attached files" }),
    ).toContainText("voice.ogg");
    await expect(form.getByRole("textbox", { name: "Message" })).toHaveValue(
      "What is said in this voice message?",
    );
  });
