import { signIn } from "./session";
import { axe, capture } from "./settings-page";
import { expect, test } from "./test";

// WEB-E2E-153: "Where tasks run" on Settings › Environments on the fake front, in the browser (ADR-0006's amendment of
// 29 Nov 2026): its part below the environments (the page still opens with its line and Add, WEB-E2E-107), at 1280 and
// 390 in both themes, Docker chosen, this computer ready
// for microVMs and one environment not yet; Build them now; choosing microVMs with its confirm and what it says; axe
// at each state; no horizontal scroll at 390.

for (const [width, name] of [
  [1280, "where-tasks-run-1280"],
  [390, "where-tasks-run-390"],
] as const)
  for (const colorScheme of ["light", "dark"] as const)
    test(`WEB-E2E-153 where tasks run at ${width} ${colorScheme}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 900 });
      await page.emulateMedia({ colorScheme });
      await signIn(page);
      await page.goto("/settings/environments");
      const section = page.getByRole("region", { name: "Where tasks run" });
      await expect(
        section.getByRole("radio", { name: "Docker containers" }),
      ).toBeChecked();
      await expect(
        section.getByText("This computer is ready for microVMs."),
      ).toBeVisible();
      await expect(
        section.getByText(/^Not ready for microVMs yet: Minimal\./),
      ).toBeVisible();
      await expect(
        section.getByText(
          "Workspaces in Docker containers: 3 · in microVMs: 0",
        ),
      ).toBeVisible();
      // Its own part, below the environments list.
      const table = page.getByRole("table", { name: "Environments" });
      await expect(table).toBeVisible();
      expect(
        await table.evaluate(
          (list, part) =>
            Boolean(
              part &&
              list.compareDocumentPosition(part) &
                Node.DOCUMENT_POSITION_FOLLOWING,
            ),
          await section.elementHandle(),
        ),
      ).toBe(true);
      expect(
        await page.evaluate(
          () => document.documentElement.scrollWidth <= window.innerWidth,
        ),
      ).toBe(true);
      await axe(page);
      await capture(page, `${name}-${colorScheme}`, { fullPage: true });
    });

test("WEB-E2E-153 builds what microVMs lack, then saves microVMs after a confirm", async ({
  page,
}) => {
  await signIn(page);
  await page.goto("/settings/environments");
  const section = page.getByRole("region", { name: "Where tasks run" });
  const save = section.getByRole("button", { name: "Save" });
  await expect(save).toBeDisabled();
  await section.getByRole("button", { name: "Build them now" }).click();
  await expect(section.getByText(/^Not ready for microVMs yet/)).toHaveCount(0);
  await expect(
    section.getByRole("button", { name: "Build them now" }),
  ).toHaveCount(0);
  await section.getByRole("radio", { name: "microVMs (Firecracker)" }).check();
  await expect(save).toBeEnabled();
  await save.click();
  const dialog = page.getByRole("dialog", {
    name: "Run new workspaces in microVMs (Firecracker)?",
  });
  await expect(
    dialog.getByText(
      "Existing workspaces keep running where they are. Desktop tasks still use Docker workspaces.",
    ),
  ).toBeVisible();
  await axe(page);
  await dialog.getByRole("button", { name: "Save" }).click();
  await expect(dialog).toHaveCount(0);
  await expect(
    section.getByText("New workspaces now run in microVMs (Firecracker)."),
  ).toBeVisible();
  await expect(
    section.getByRole("radio", { name: "microVMs (Firecracker)" }),
  ).toBeChecked();
  await expect(save).toBeDisabled();
  await axe(page);
});
