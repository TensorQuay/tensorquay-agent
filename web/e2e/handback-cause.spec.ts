import { randomUUID } from "node:crypto";

import { signIn } from "./session";
import { expect, resetFront, test, type Page } from "./test";

// WEB-E2E-203 (ADR-0039 §6, amended 19 Dec 2026): when the desktop stops under a Take over, the transcript's line says
// so, after the time held, and not that its page closed; the panel offers Take over again once a desktop runs; after a
// reload the same line, read from the stored notices, once. On the fake front, whose screen records the cause as the
// gateway does.

const STOPPED =
  /^The desktop stopped unexpectedly after \d+ s, which ended the Take over\.$/;

async function desktopTask(page: Page): Promise<string> {
  const response = await page.request.post("/api/v1/conversations", {
    headers: { "Idempotency-Key": randomUUID() },
    data: {
      title: "Sign in to the shop",
      model_route: "local",
      template: "desktop",
    },
  });
  expect(response.status()).toBe(201);
  const { id } = (await response.json()) as { id: string };
  return id;
}

const fake = (id: string) =>
  `/__fake/screen?conversation=${encodeURIComponent(id)}`;

test.beforeEach(async ({ request }) => {
  await resetFront(request, ["desktop"]);
});

for (const width of [1280, 390] as const)
  test(`WEB-E2E-203 a desktop that stopped under a Take over is said so (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height: width === 390 ? 844 : 800 });
    await signIn(page);
    const id = await desktopTask(page);
    await page.goto(`/c/${encodeURIComponent(id)}`);
    await page.getByRole("button", { name: "Screen", exact: true }).click();
    const panel = page.getByRole("region", { name: "Screen" });
    await panel.getByRole("button", { name: "Take over" }).click();
    await expect(panel.getByRole("status").first()).toHaveText(
      /^You have control\./,
    );
    // Held over a second, so the line has a time to say.
    await page.waitForTimeout(1_200);

    // The desktop stops unexpectedly under the person.
    expect(
      (
        await page.request.post(fake(id), {
          data: { ended: "sandbox_ended", why: "lost" },
        })
      ).status(),
    ).toBe(204);
    await expect(page.getByText(STOPPED)).toHaveCount(1);
    await expect(page.getByText(/its page closed/)).toHaveCount(0);
    await expect(panel.getByRole("status").first()).toHaveText(
      "The desktop isn't running. It starts when you send a message.",
    );
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    ).toBe(true);

    // A desktop runs again: the panel offers Take over; the reloaded page reads the stored line, once.
    await page.request.post(fake(id), { data: { refuse: null } });
    await page.reload();
    await page.getByRole("button", { name: "Screen", exact: true }).click();
    await expect(
      page
        .getByRole("region", { name: "Screen" })
        .getByRole("button", { name: "Take over" }),
    ).toBeVisible();
    await expect(page.getByText(STOPPED)).toHaveCount(1);
    await expect(page.getByText(/its page closed/)).toHaveCount(0);
  });
