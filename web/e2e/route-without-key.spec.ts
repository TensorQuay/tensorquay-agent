import type { Locator } from "@playwright/test";

import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { signIn } from "./session";
import { expect, test } from "./test";

/** Seen whole, with nothing over it: in the viewport alone, it could lie under the page's Save bar. */
const uncovered = (locator: Locator) =>
  expect
    .poll(() =>
      locator.evaluate((element) => {
        const box = element.getBoundingClientRect();
        return [box.top + 2, box.bottom - 2].every(
          (y) =>
            document.elementFromPoint(box.left + box.width / 2, y) === element,
        );
      }),
    )
    .toBe(true);

// WEB-E2E-270 (WEB-U-792, WEB-U-793): a check finds the key missing, Add a key leads to its box, and Save asks about a
// key that was typed under Paste key and not stored. Nothing is saved: the front's models are every test's.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-270 a route without a key is given one, ${width}`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await page.emulateMedia({ reducedMotion: "reduce" });
    await page.route("**/api/v1/admin/routes", async (route) => {
      if (route.request().method() !== "GET") return route.fallback();
      const response = await route.fetch();
      const list = (await response.json()) as {
        items: Record<string, unknown>[];
      };
      return route.fulfill({
        response,
        json: {
          ...list,
          items: list.items.map((item) =>
            item["display_name"] === "DeepSeek Flash"
              ? {
                  ...item,
                  auth: { kind: "none" },
                  key_ref: null,
                  key_missing: false,
                }
              : item,
          ),
        },
      });
    });
    await page.route("**/api/v1/admin/routes/*/probe", (route) =>
      route.fulfill({
        json: {
          probe: {
            state: "failed",
            probed_at: new Date().toISOString(),
            route_version: 1,
            observed: {
              ok: false,
              streaming: null,
              tool_call: "not_run",
              round_trip: "not_run",
              usage: { reported: false, cached: false, reasoning: false },
              reasoning_accepted: null,
              first_byte_ms: null,
              total_ms: 180,
              tokens: { prompt: 0, completion: 0 },
              failure: {
                code: "auth_rejected",
                status: 401,
                excerpt: "no key",
              },
              warnings: [],
            },
          },
        },
      }),
    );
    const still = async (name: string) => {
      expect(
        await page.evaluate(
          () =>
            document.documentElement.scrollWidth -
            document.documentElement.clientWidth,
        ),
      ).toBeLessThanOrEqual(0);
      expect(await axeViolations(page)).toEqual([]);
      await capture(page, `route-key-${name}-${width}`);
    };
    await signIn(page);
    await page.goto("/settings/models");
    await page
      .getByRole("button", { name: "More actions for route DeepSeek Flash" })
      .click();
    await page
      .getByRole("menuitem", { name: "Check route DeepSeek Flash" })
      .click();
    const dialog = page.getByRole("dialog");
    await dialog.getByRole("button", { name: "Run check" }).click();
    await expect(
      dialog
        .getByRole("region", { name: "Check result" })
        .getByText("The server asks for a key, and this route has none."),
    ).toBeVisible();
    await still("check");
    await dialog.getByRole("button", { name: "Add a key" }).click();
    // The box, not the section of the same name around it.
    const key = page
      .getByLabel("Key", { exact: true })
      .and(page.locator("input"));
    await expect(key).toBeFocused();
    await uncovered(key);
    // Its other way, an existing key, stands in the same column.
    const left = (locator: Locator) =>
      locator.evaluate((element) =>
        Math.round(element.getBoundingClientRect().left),
      );
    const existing = page.getByRole("button", {
      name: "Use an existing shared key",
    });
    expect(await left(existing)).toBe(await left(key));
    await still("box");

    // The other way in: Paste key, and Save before Store key.
    await page
      .getByRole("button", { name: "Use an existing shared key" })
      .click();
    await page.getByRole("button", { name: "Paste key", exact: true }).click();
    const panel = page.getByRole("group", { name: "Paste a key" });
    await panel
      .getByLabel("Key", { exact: true })
      .fill("fake-provider-key-e2e");
    await page.getByRole("button", { name: "Save", exact: true }).click();
    await expect(
      panel.getByText("The key you typed isn't stored yet."),
    ).toBeVisible();
    const both = panel.getByRole("button", { name: "Store key and save" });
    await expect(both).toBeFocused();
    await uncovered(both);
    await still("save");
  });
