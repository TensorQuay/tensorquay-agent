import { expect, type Page } from "@playwright/test";

import { modelName } from "../../src/conversations/model-name";
import { closeChoices, openChoices } from "../choices";

/** A model's label as a literal piece of a regular expression. */
const escaped = (text: string) => text.replace(/[.*+?^${}()|[\]\\]/g, "\\$&");

/** Inspect application-owned copy separately from arbitrary user messages and tool output. */
export async function humanChrome(page: Page) {
  await expect(
    page.getByRole("navigation").locator("[disabled], [aria-disabled=true]"),
  ).toHaveCount(0);
  const bar = page.getByRole("region", { name: "Task header" });
  // The header holds the title, the status and the model and environment pickers; the composer none (WEB-U-113).
  await expect(bar.getByRole("button", { name: /^Model:/ })).toHaveCount(1);
  await expect(
    page
      .getByRole("form", { name: "Message composer" })
      .getByRole("button", { name: /^Model:/ }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("form", { name: "Message composer" }).getByRole("combobox"),
  ).toHaveCount(0);
  const title = await bar.getByRole("heading").innerText();
  await expect(page).toHaveTitle(`${title} · TensorQuay Agent`);
  const visible = await page
    .locator(
      ".app-sidebar, .conversation-bar, .environment-status, [role=alert]",
    )
    .evaluateAll((elements) =>
      elements
        .filter((element) => element.checkVisibility())
        .map((element) => (element as HTMLElement).innerText)
        .join("\n"),
    );
  expect(
    visible,
    "copy: application chrome must not expose internal state words",
  ).not.toMatch(/\b(sandbox|idle)\b/i);
  await openChoices(page);
  const choice = page.getByRole("button", { name: /^Model:/ });
  const response = await page.request.get("/api/v1/models");
  expect(response.status()).toBe(200);
  const models = (await response.json()) as {
    items: { name: string; model: string; display_name?: string }[];
  };
  // Waited for, not read once: right after sign-in the picker can still show its first label while the catalogue
  // loads (E2E-PROFILE-018 failed so on 5 Dec 2026, 522 ms after sign-in). A failure prints the label it found.
  const names = models.items.map((model) => modelName(model));
  expect(names.length, "the public catalogue lists a model").toBeGreaterThan(0);
  await expect(
    choice,
    "copy: selected model exists in the public catalogue",
  ).toHaveText(new RegExp(`^(${names.map(escaped).join("|")})$`), {
    useInnerText: true,
  });
  await closeChoices(page);
  await expect(
    page.getByRole("button", { name: /Jump to latest.*0 new/ }),
  ).toHaveCount(0);
}
