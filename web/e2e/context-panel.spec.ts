import { createConversation, signIn } from "./session";
import { axe, capture } from "./settings-page";
import { expect, test, type Page } from "./test";

async function run(page: Page, text: string) {
  await page.getByLabel("Message", { exact: true }).fill(text);
  await page.getByRole("button", { name: "Send" }).click();
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
    timeout: 30_000,
  });
}

// FR-11: what the latest run loaded, in plain words, from the task's menu and by keyboard (WEB-U-046, WEB-U-902).
for (const [width, theme] of [
  [1280, "light"],
  [1440, "dark"],
] as const)
  test(`WEB-U-046 the context panel ${width} ${theme}`, async ({ page }) => {
    await page.setViewportSize({ width, height: 900 });
    await page.emulateMedia({ colorScheme: theme });
    await signIn(page);
    await page.goto(await createConversation(page));
    // Below 1280 px the panel starts closed and floats over the transcript: open it.
    const toggle = page.getByRole("button", { name: "Files", exact: true });
    if ((await toggle.getAttribute("aria-expanded")) !== "true")
      await toggle.click();
    const panel = page.getByRole("complementary", { name: "Files" });
    const tabs = panel.getByRole("tablist", { name: "Task views" });
    const more = page
      .getByRole("button", { name: /^More actions for / })
      .last();
    const item = page.getByRole("menuitem", { name: "What the agent read" });
    // The entry is there only once a run has loaded something.
    await more.click();
    await expect(page.getByRole("menuitem").first()).toBeVisible();
    await expect(item).toHaveCount(0);
    await page.keyboard.press("Escape");
    await run(page, "Load the context");
    await expect(tabs.getByRole("tab")).toHaveText(["Files", "Changes"]);
    await more.focus();
    await page.keyboard.press("Enter");
    await item.focus();
    await page.keyboard.press("Enter");
    const view = panel.getByRole("region", { name: "What the agent read" });
    await expect(
      panel.getByRole("heading", { name: "What the agent read" }),
    ).toBeVisible();
    const files = view.getByRole("region", { name: "Instructions · 2" });
    await expect(files.getByRole("listitem")).toHaveText([
      "AGENTS.md",
      /services\/billing\/AGENTS\.md\s*Shortened/,
    ]);
    const skills = view.getByRole("region", { name: "Skills · 2" });
    await expect(skills).toContainText("For everyone");
    await expect(skills).toContainText("Yours");
    await expect(
      view.getByRole("region", { name: "Not loaded · 2" }),
    ).toContainText(
      "A skill with the same name in your own skills is used instead.",
    );
    expect(
      await panel.evaluate(
        (element) => element.scrollWidth - element.clientWidth,
      ),
    ).toBeLessThanOrEqual(0);
    await axe(page);
    await capture(page, `context-panel-${width}-${theme}`);
    await run(page, "Load the context again");
    await expect(
      view.getByRole("region", { name: "Instructions · 1" }),
    ).toBeVisible();
    await expect(view.getByRole("region", { name: /^Skills/ })).toHaveCount(0);
  });
