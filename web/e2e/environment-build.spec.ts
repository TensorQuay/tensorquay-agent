import { mkdir } from "node:fs/promises";
import { join } from "node:path";

import AxeBuilder from "@axe-core/playwright";

import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await mkdir(directory, { recursive: true });
  await page.screenshot({
    path: join(directory, `environment-build-${name}.png`),
  });
}

const WAITS =
  "Preparing this environment. Your message goes as soon as it's ready. This can take a few minutes.";

for (const width of [390, 1280])
  for (const colorScheme of ["light", "dark"] as const) {
    test(`WEB-E2E-394 a message waits while its environment is prepared ${width} ${colorScheme}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 844 });
      await page.emulateMedia({ colorScheme });
      await signIn(page);
      const path = await createConversation(page);
      const id = path.slice("/c/".length);
      await page.goto(path);
      const bar = page.getByRole("region", { name: "Task header" });
      const input = page.getByRole("textbox", { name: "Message" });
      const advance = async () => {
        const moved = await page.request.post(
          `/api/v1/conversations/${id}/_fixture/admission`,
        );
        expect(moved.status()).toBe(200);
      };
      const line = page.locator(".run-sentence");
      await input.fill("Wait for the build");
      await input.press("Enter");
      await expect(bar.getByRole("status")).toHaveText(WAITS);
      // Said whole on the page, once, and nothing of it cut on a phone.
      await expect(line).toHaveText(WAITS);
      expect(
        await line.evaluate(
          (node) =>
            node.scrollWidth <= node.clientWidth &&
            node.scrollHeight <= node.clientHeight,
        ),
      ).toBe(true);
      expect((await new AxeBuilder({ page }).analyze()).violations).toEqual([]);
      await capture(page, `${width}-${colorScheme}-waits`);
      // A page opened meanwhile says the same, and the message can be taken back.
      await page.reload();
      await expect(line).toHaveText(WAITS);
      const mine = page.getByRole("article", { name: "Your message" });
      await mine.getByRole("button", { name: "Cancel this message" }).click();
      await expect(mine).toHaveCount(0);
      await expect(line).toHaveCount(0);
      // Sent again, it goes by itself once the environment is ready.
      await expect(input).toBeEnabled();
      await input.fill("Wait for the build");
      await input.press("Enter");
      await expect(line).toHaveText(WAITS);
      await advance();
      await expect(bar.getByRole("status")).toHaveText("Starting…");
      await advance();
      await expect(bar.getByRole("status")).toHaveText("Done");
      await expect(mine).toHaveCount(1);
    });

    test(`WEB-E2E-394 an administrator reads where new workspaces go meanwhile ${width} ${colorScheme}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 844 });
      await page.emulateMedia({ colorScheme });
      let runs = false;
      await page.route("**/api/v1/admin/sandbox-backend", (route) =>
        route.fulfill({
          json: {
            default: "firecracker",
            chosen: "firecracker",
            configured: "docker",
            version: 3,
            docker: { ready: true, reason: null },
            firecracker: runs
              ? { ready: true, reason: null }
              : { ready: false, reason: "kvm" },
            environments: runs
              ? [
                  {
                    name: "workstation",
                    display_name: "Workstation",
                    rootfs: "failed",
                  },
                ]
              : [],
            workspaces: { docker: 2, firecracker: 1 },
          },
        }),
      );
      await signIn(page);
      for (const [path, name] of [
        ["/settings/status", "status"],
        ["/settings/environments", "environments"],
      ] as const) {
        runs = false;
        await page.goto(path);
        await expect(
          page.getByText(
            "New workspaces run in Docker for now: microVMs can't start here.",
          ),
        ).toBeVisible();
        runs = true;
        await page.reload();
        const failed = page.getByText(
          "New workspaces with these environments run in Docker for now, because their build failed: Workstation.",
        );
        await expect(failed).toBeVisible();
        await failed.scrollIntoViewIfNeeded();
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= innerWidth,
          ),
        ).toBe(true);
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual(
          [],
        );
        await capture(page, `${width}-${colorScheme}-${name}`);
      }
    });

    // An installation with microVMs only, after an upgrade: nothing is broken while the gateway builds (WEB-U-915).
    test(`WEB-E2E-394 an administrator reads that new tasks wait for the build ${width} ${colorScheme}`, async ({
      page,
    }) => {
      await page.setViewportSize({ width, height: 844 });
      await page.emulateMedia({ colorScheme });
      let built = false;
      await page.route("**/api/v1/admin/sandbox-backend", (route) =>
        route.fulfill({
          json: {
            default: "firecracker",
            chosen: null,
            configured: "firecracker",
            version: 1,
            docker: { ready: false, reason: "not_configured" },
            firecracker: { ready: true, reason: null },
            environments: [
              {
                name: "workstation",
                display_name: "Workstation",
                rootfs: built ? "ready" : "building",
              },
            ],
            workspaces: { docker: 0, firecracker: 3 },
          },
        }),
      );
      await page.route("**/readyz?detail=1", async (route) => {
        const answer = await route.fetch();
        const detail = (await answer.json()) as {
          checks: Record<string, boolean>;
          sandbox: Record<string, string>;
          templates: Record<string, unknown>;
        };
        await route.fulfill({
          status: built ? 200 : 503,
          json: {
            ...detail,
            ready: built,
            checks: {
              ...detail.checks,
              image_present: built,
              runtime_revision: built,
              ...(built ? {} : { runtime_revision_asked: false }),
            },
            sandbox: { ...detail.sandbox, backend: "firecracker" },
            templates: { ...detail.templates, default: "workstation" },
          },
        });
      });
      await signIn(page);
      for (const [path, name, ready] of [
        ["/settings/status", "status-waits", "New tasks can start."],
        ["/settings", "overview-waits", "All 5 checks pass. Tasks can start."],
      ] as const) {
        built = false;
        await page.goto(path);
        await expect(
          page.getByText(
            "New tasks wait while their environment is being prepared. They start by themselves as soon as it's ready.",
          ),
        ).toBeVisible();
        await expect(page.getByText(/can't start|Build or load/)).toHaveCount(
          0,
        );
        expect(
          await page.evaluate(
            () => document.documentElement.scrollWidth <= innerWidth,
          ),
        ).toBe(true);
        expect((await new AxeBuilder({ page }).analyze()).violations).toEqual(
          [],
        );
        await capture(page, `${width}-${colorScheme}-${name}`);
        built = true;
        await page.reload();
        await expect(page.getByText(ready)).toBeVisible();
      }
    });
  }
