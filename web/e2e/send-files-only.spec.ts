import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

const PNG = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg==",
  "base64",
);

// WEB-E2E-156 (backs WEB-U-566; the owner's ask of 10 Dec 2026): a file or a photo is sent with nothing typed, by
// Send and by Enter, at a desktop width and a phone's; the request carries the standard line and the upload's path.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-156 a file alone is sent ${width}`, async ({ page }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await signIn(page);
    await page.goto(await createConversation(page));
    const form = page.getByRole("form", { name: "Message composer" });
    const input = form.getByRole("textbox", { name: "Message" });
    const send = form.getByRole("button", { name: "Send" });
    const chips = form.getByRole("list", { name: "Attached files" });
    const yours = page.getByRole("article", { name: "Your message" });
    const status = page.getByLabel("Run status");

    // Nothing typed and nothing attached: Send waits.
    await expect(send).toBeDisabled();
    await page
      .getByLabel("Choose files to attach")
      .setInputFiles([
        { name: "photo.png", mimeType: "image/png", buffer: PNG },
      ]);
    await expect(chips.getByRole("listitem")).toHaveAttribute(
      "data-status",
      "done",
    );
    // The photo alone: Send is filled and available, the box still empty.
    await expect(input).toHaveValue("");
    await expect(send).toBeEnabled();
    await expect(send).toHaveAttribute("data-fill", "ink");
    await capture(page, `send-file-alone-ready-${width}`);
    expect(await axeViolations(page)).toEqual([]);
    const first = page.waitForRequest(
      (request) =>
        request.method() === "POST" && request.url().endsWith("/messages"),
    );
    await send.click();
    expect((await first).postDataJSON()).toEqual({
      text: "See what I've attached.",
      attachments: ["uploads/photo.png"],
      // The browser's own zone goes with it (WEB-U-720).
      time_zone: expect.any(String) as string,
    });
    await expect(yours.first()).toContainText("See what I've attached.");
    await expect(chips.getByRole("listitem")).toHaveCount(0);
    await expect(status).toHaveText(/^Done/, { timeout: 30_000 });
    // A sent image shows as its picture, any other file as its name.
    await expect(
      yours
        .first()
        .getByRole("list", { name: "Attached files" })
        .getByRole("listitem"),
    ).toHaveCount(1);

    // Two files and Enter in the empty box: the same line.
    await page.getByLabel("Choose files to attach").setInputFiles([
      { name: "a.csv", mimeType: "text/csv", buffer: Buffer.from("a,b\n") },
      { name: "b.csv", mimeType: "text/csv", buffer: Buffer.from("c,d\n") },
    ]);
    await expect(chips.getByRole("listitem")).toHaveCount(2);
    for (const chip of await chips.getByRole("listitem").all())
      await expect(chip).toHaveAttribute("data-status", "done");
    const second = page.waitForRequest(
      (request) =>
        request.method() === "POST" && request.url().endsWith("/messages"),
    );
    await input.focus();
    await page.keyboard.press("Enter");
    expect((await second).postDataJSON()).toEqual({
      text: "See what I've attached.",
      attachments: ["uploads/a.csv", "uploads/b.csv"],
      // The browser's own zone goes with it (WEB-U-720).
      time_zone: expect.any(String) as string,
    });
    await expect(yours).toHaveCount(2);
    await expect(status).toHaveText(/^Done/, { timeout: 30_000 });
    // The sent message lists its files once the gateway has recorded it.
    await expect(
      yours
        .last()
        .getByRole("list", { name: "Attached files" })
        .getByRole("listitem"),
    ).toHaveText(["a.csv", "b.csv"]);
    await capture(page, `send-file-alone-sent-${width}`);
    expect(await axeViolations(page)).toEqual([]);
  });
