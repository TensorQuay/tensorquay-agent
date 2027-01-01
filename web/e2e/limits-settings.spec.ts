import { randomUUID } from "node:crypto";

import { picker } from "./choices";
import { signIn } from "./session";
import { axe, capture, fitsColumn } from "./settings-page";
import { expect, resetFront, test, type Page } from "./test";

// The Limits page on the admin limits API (slice 5, ADR-0028; WEB-U-041 browser part), keyboard only, at the widths
// UI-GUIDELINES §17.2 asks for in both themes. Each run sets one limit and resets it, so the shared fake store is
// back where it started.

async function setIdle(page: Page, minutes: number) {
  await page.getByRole("button", { name: "Edit Sleep after idle" }).focus();
  await page.keyboard.press("Enter");
  const dialog = page.getByRole("dialog", { name: "Edit Sleep after idle" });
  // Edited in the unit the table shows (minutes here), with the range in that unit.
  await expect(picker(page, "Unit", dialog)).toHaveAccessibleName(
    "Unit: Minutes",
  );
  await expect(dialog.getByText("From 1 to 1440.")).toBeVisible();
  const field = dialog.getByRole("spinbutton", { name: "Value" });
  await field.focus();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type("0.5");
  await page.keyboard.press("Enter");
  await expect(
    dialog.getByText("Enter a number from 1 to 1440."),
  ).toBeVisible();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type(String(minutes));
  await axe(page);
  await page.keyboard.press("Enter");
  await expect(
    page.getByText(`Saved Sleep after idle: ${minutes} min.`),
  ).toBeVisible();
}

async function resetIdle(page: Page) {
  await page.getByRole("button", { name: "Edit Sleep after idle" }).click();
  await page
    .getByRole("dialog", { name: "Edit Sleep after idle" })
    .getByRole("button", { name: "Reset to the configuration file's value" })
    .click();
  const dialog = page.getByRole("dialog", {
    name: "Reset Sleep after idle to 15 min?",
  });
  await dialog.getByRole("button", { name: "Reset limit" }).click();
  await expect(
    page.getByText("Reset Sleep after idle to 15 min."),
  ).toBeVisible();
  // Back at the configuration file's value, nothing is set here to reset (WEB-U-041).
  await page.getByRole("button", { name: "Edit Sleep after idle" }).click();
  const edit = page.getByRole("dialog", { name: "Edit Sleep after idle" });
  await expect(edit.getByRole("button", { name: /^Reset/ })).toHaveCount(0);
  await edit.getByRole("button", { name: "Cancel" }).click();
}

for (const [index, width] of [1024, 1280].entries())
  for (const colorScheme of ["light", "dark"] as const)
    test(`WEB-U-041 limits for administrators ${width} ${colorScheme}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme });
      await signIn(page);
      await page.goto("/settings/limits");
      await expect(page).toHaveTitle("Limits · TensorQuay Agent");
      const slots = page.getByRole("row", { name: /Tasks running at once/ });
      // WEB-U-041: what differs from the configuration file, in a sentence.
      await expect(
        slots.getByText(
          "Lowered from 12 tasks when the configuration file changed; 8 tasks is the most allowed.",
        ),
      ).toBeVisible();
      // Sizes are each environment's now; the page shows only the configuration file's ceiling for them.
      await expect(
        page.getByRole("row", { name: /per environment/ }),
      ).toHaveCount(0);
      await expect(
        page.getByRole("region", { name: "Largest environment" }),
      ).toContainText("Environments can use up to 8 CPUs, 16 GB of memory");
      // ADR-0035: nothing is parked, so there is no limit for it.
      await expect(page.getByRole("row", { name: /^Park / })).toHaveCount(0);
      // Rows hold only Edit; a reset is in the edit dialog.
      await expect(page.getByRole("button", { name: /^Reset / })).toHaveCount(
        0,
      );
      await fitsColumn(page, /^Edit /);
      await axe(page);
      await capture(page, `limits-list-${width}-${colorScheme}`);
      await setIdle(page, 20 + index * 2 + (colorScheme === "dark" ? 1 : 0));
      await capture(page, `limits-saved-${width}-${colorScheme}`);
      await resetIdle(page);
      await axe(page);
    });

test("WEB-U-041 members see no Limits section", async ({ page }) => {
  const response = await page.request.post("/api/v1/auth/login", {
    data: {
      email: "colleague@example.invalid",
      password: "synthetic-browser-password",
    },
  });
  expect(response.status()).toBe(200);
  await page.goto("/settings/limits");
  await expect(
    page.getByText("Only administrators can manage limits."),
  ).toBeVisible();
  await expect(
    page
      .getByRole("navigation", { name: "Settings sections" })
      .getByRole("link", { name: "Limits" }),
  ).toHaveCount(0);
});

// WEB-U-775 (25 Dec 2026): on an ordinary installation ("file-limits"), the longest life's note is the only
// long one in its table, so its words alone decide whether the rows are cards. They never do, and are never cut.
// WEB-U-801 (F197): nor does "Set here" on any other limit, which held 30 % of the table for its two words.
for (const [id, by, key, value] of [
  ["WEB-U-775", "the file", null, 0],
  // Seven days, set here: what an administrator does whose watchers ended overnight.
  ["WEB-U-775", "hand", "sandbox.max_lifetime_seconds", 604_800],
  ["WEB-U-801", "hand, another limit", "sandbox.idle_seconds", 1_800],
] as const)
  test(`${id} a note never turns the limits into cards, set by ${by}`, async ({
    page,
  }) => {
    test.setTimeout(120_000);
    await resetFront(page.request, ["file-limits"]);
    await signIn(page);
    if (key) {
      const listed = (await (
        await page.request.get("/api/v1/admin/limits")
      ).json()) as { items: { key: string; version: number }[] };
      const set = await page.request.put(`/api/v1/admin/limits/${key}`, {
        data: {
          value,
          version: listed.items.find((item) => item.key === key)?.version,
        },
        headers: { "Idempotency-Key": randomUUID() },
      });
      expect(set.status()).toBe(200);
    }
    // The language is kept by the page's own address: it must be open first.
    await page.goto("/settings/limits");
    const table = page.locator(".data-table-scroll").first();
    for (const language of [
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
    ]) {
      await page.evaluate(
        (value) => localStorage.setItem("tensorquay-language", value),
        language,
      );
      await page.goto("/settings/limits");
      const note = table.locator(".cell-note");
      await expect(note).toHaveCount(id === "WEB-U-801" ? 2 : 1);
      await page.evaluate(() => document.fonts.ready);
      /** At each width: a table or cards, and whether a note is cut. */
      const forms = async () => {
        const seen: { width: number; cards: boolean; cut: boolean }[] = [];
        for (const width of [1024, 1224, 1280, 1366, 1440]) {
          await page.setViewportSize({ width, height: 900 });
          seen.push(
            await table.evaluate(async (area, at) => {
              for (let frame = 0; frame < 3; frame += 1)
                await new Promise(requestAnimationFrame);
              // The words are in a box of their own, which is what is cut.
              const words = [...area.querySelectorAll(".cell-note > span")];
              return {
                width: at,
                cards: area.hasAttribute("data-cards"),
                cut: words.some((each) => each.scrollWidth > each.clientWidth),
              };
            }, width),
          );
        }
        return seen;
      };
      const words = (await note.allTextContents()).join('", "');
      const withNote = await forms();
      await note.evaluateAll((lines) => {
        for (const line of lines) (line as HTMLElement).style.display = "none";
      });
      const without = await forms();
      const cards = (seen: typeof withNote) =>
        seen.filter((form) => form.cards).map((form) => form.width);
      console.log(
        `${id} limits, set by ${by}, ${language}: "${words}", cards at ${JSON.stringify(cards(withNote))}, without the note ${JSON.stringify(cards(without))}, cut at ${JSON.stringify(withNote.filter((form) => form.cut).map((form) => form.width))}`,
      );
      expect
        .soft(cards(withNote), `${language}: where the limits are cards`)
        .toEqual(cards(without));
      expect
        .soft(
          withNote.filter((form) => form.cut),
          `${language}: the note cut`,
        )
        .toEqual([]);
    }
  });

// Tokens per team set to Unlimited and back to a number (18.6.7), by keyboard on a phone's width, kept over a reload; its words
// fit the dialog in every language.
test("WEB-E2E-405 Tokens per team is set to Unlimited and back", async ({
  page,
}) => {
  test.slow();
  await resetFront(page.request, ["agent-teams"]);
  await page.setViewportSize({ width: 390, height: 844 });
  await signIn(page);
  await page.goto("/settings/limits");
  const row = page.getByRole("row", { name: /Tokens per team/ });
  const open = async () => {
    await page.getByRole("button", { name: "Edit Tokens per team" }).focus();
    await page.keyboard.press("Enter");
  };
  const dialog = page.getByRole("dialog", { name: "Edit Tokens per team" });
  const tick = dialog.getByRole("checkbox", { name: "Unlimited" });
  const field = dialog.getByRole("spinbutton", { name: "Value (tokens)" });
  await open();
  await field.focus();
  await page.keyboard.press("Tab");
  await expect(tick).toBeFocused();
  await page.keyboard.press("Space");
  await expect(tick).toBeChecked();
  await expect(field).toBeDisabled();
  await expect(
    dialog.getByText(/a team already running keeps its budget and time/),
  ).toBeVisible();
  await axe(page);
  await capture(page, "limits-unlimited-390");
  await page.keyboard.press("Enter");
  await expect(
    page.getByText("Saved Tokens per team: Unlimited."),
  ).toBeVisible();
  await page.reload();
  await expect(row).toContainText("Unlimited");
  await expect(row).not.toContainText("000");
  await open();
  await expect(tick).toBeChecked();
  await tick.focus();
  await page.keyboard.press("Space");
  await field.focus();
  await page.keyboard.press("ControlOrMeta+a");
  await page.keyboard.type("1000000000");
  await page.keyboard.press("Enter");
  await expect(
    page.getByText(/^Saved Tokens per team: 1(\D000){3} tokens\.$/),
  ).toBeVisible();
  for (const language of [
    "es",
    "fr",
    "ja",
    "ko",
    "ms",
    "ta",
    "th",
    "vi",
    "zh-Hans",
  ]) {
    await page.evaluate(
      (value) => localStorage.setItem("tensorquay-language", value),
      language,
    );
    await page.goto("/settings/limits");
    // Found by its value, however the language groups its digits: its name is in the page's language.
    await page
      .getByRole("row")
      .filter({ hasText: /1(\D?0){9}/ })
      .getByRole("button")
      .click();
    const shown = page.getByRole("dialog");
    await shown.getByRole("checkbox").check();
    await expect(shown.getByRole("spinbutton")).toBeDisabled();
    expect
      .soft(
        await shown.evaluate((box) => box.scrollWidth - box.clientWidth),
        `${language}: the dialog is too wide`,
      )
      .toBeLessThanOrEqual(0);
    await capture(page, `limits-unlimited-390-${language}`);
  }
  await resetFront(page.request);
});
