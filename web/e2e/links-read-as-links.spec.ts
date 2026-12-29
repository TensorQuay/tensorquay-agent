import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test, type Locator, type Page } from "./test";

/** A link in the page's text: underlined, in the text's own colour, with room to hit, and the ring for the keyboard. */
async function readsAsLink(page: Page, link: Locator) {
  await expect(link).toBeVisible();
  await expect(link).toHaveCSS("text-decoration-line", "underline");
  const ink = await page.evaluate(() => getComputedStyle(document.body).color);
  await expect(link).toHaveCSS("color", ink);
  expect((await link.boundingBox())?.height).toBeGreaterThanOrEqual(32);
  // Reached by keyboard: focus moves away and back by Tab, so the browser draws the ring.
  await link.focus();
  await page.keyboard.press("Shift+Tab");
  await expect(link).not.toBeFocused();
  await expect(link).toHaveCSS("outline-style", "none");
  await page.keyboard.press("Tab");
  await expect(link).toBeFocused();
  await expect(link).toHaveCSS("outline-style", "solid");
}

// WEB-E2E-314 (found on 27 Dec 2026 in pictures from the real stack): links that a person has to press to go on looked like
// plain text, while their cases were green. One sentence looks the same wherever it stands.
for (const colorScheme of ["light", "dark"] as const) {
  test(`WEB-E2E-314 the way to a key a task lacks reads as a link, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    await signIn(page);
    const input = page.getByLabel("Message", { exact: true });
    for (const [text, links] of [
      [
        "Work without my keys",
        [
          // A connector left out as the run starts, a connector's call, a push.
          ["Add your key for ledger", "/settings/keys"],
          ["Add your key for tracker", "/settings/keys"],
          ["Add the key for git.example.invalid", "/settings/keys"],
        ],
      ],
      [
        "Call keyed services",
        [
          [
            "Add a key for git.acme.lan:8443",
            "/settings/keys/new?address=git.acme.lan%3A8443",
          ],
        ],
      ],
    ] as const) {
      await page.goto(await createConversation(page));
      await input.fill(text);
      await input.press("Enter");
      await expect(page.getByLabel("Run status")).toHaveText(/^(Done|Failed)/);
      const group = page.getByRole("button", { name: /Worked for/ }).first();
      if ((await group.getAttribute("aria-expanded")) === "false")
        await group.click();
      for (const [name, href] of links) {
        const link = page.getByRole("link", { name, exact: true });
        await expect(link).toHaveAttribute("href", href);
        await readsAsLink(page, link);
      }
      expect(await axeViolations(page)).toEqual([]);
      await capture(
        page,
        `link-${text.toLowerCase().replaceAll(" ", "-")}-${colorScheme}`,
      );
    }
  });

  test(`WEB-E2E-314 the way to a refused default reads as a link, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    // The gateway's own list, with its default refused.
    await page.route("**/api/v1/admin/templates", async (route) => {
      if (route.request().method() !== "GET") return route.fallback();
      const response = await route.fetch();
      const list = (await response.json()) as {
        items: { is_default: boolean; check: Record<string, unknown> }[];
      };
      for (const item of list.items)
        if (item.is_default)
          item.check = {
            ...item.check,
            state: "refused",
            reason: "not_derived",
          };
      return route.fulfill({ response, json: list });
    });
    await signIn(page);
    await page.goto("/settings/environments");
    const notice = page.getByRole("region", {
      name: "New tasks cannot start in the default environment",
    });
    await readsAsLink(page, notice.getByRole("link", { name: /^Go to / }));
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `link-refused-default-${colorScheme}`);
  });

  test(`WEB-E2E-314 the ways on from Status read as links, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    // The gateway's own answer, with its default refused and a container left behind.
    await page.route(/\/readyz\?detail=1$/, async (route) => {
      const response = await route.fetch();
      const detail = (await response.json()) as {
        templates: Record<string, unknown>;
        sandboxes: { left_behind: Record<string, unknown> };
      };
      Object.assign(detail.templates, {
        default_offered: false,
        default_reason: "not_derived",
      });
      Object.assign(detail.sandboxes.left_behind, {
        containers: 1,
        oldest_seconds: 660,
        reason: "engine_timeout",
      });
      return route.fulfill({ response, json: detail });
    });
    await signIn(page);
    await page.goto("/settings/status");
    for (const name of ["Open Environments", "Open Sandboxes"])
      await readsAsLink(page, page.getByRole("link", { name, exact: true }));
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `link-status-${colorScheme}`);
  });

  test(`WEB-E2E-314 the only way on from a spent link reads as one, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    for (const kind of ["join", "reset"]) {
      await page.goto(`/${kind}/not-a-valid-link`);
      const link = page.getByRole("link", { name: "Sign in", exact: true });
      await expect(link).toHaveAttribute("href", "/login");
      await readsAsLink(page, link);
      expect(await axeViolations(page)).toEqual([]);
      await capture(page, `link-spent-${kind}-${colorScheme}`);
    }
  });

  test(`WEB-E2E-314 the way to the key a model's check lacks reads as a link, ${colorScheme}`, async ({
    page,
  }) => {
    await page.emulateMedia({ colorScheme, reducedMotion: "reduce" });
    await page.route("**/api/v1/admin/routes/*/probe", (route) =>
      route.fulfill({
        status: 409,
        json: {
          error: { code: "key_missing", message: "no key", retryable: false },
        },
      }),
    );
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
    const link = dialog.getByRole("link", {
      name: "Add it under Keys › Shared",
      exact: true,
    });
    await expect(link).toHaveAttribute("href", "/settings/keys/shared");
    await readsAsLink(page, link);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `link-check-without-key-${colorScheme}`);
  });
}
