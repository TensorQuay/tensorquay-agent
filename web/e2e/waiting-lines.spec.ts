import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-231 (backs WEB-U-808, GW-I-581, GW-I-596; ADR-0048 section 14): overnight the provider refused what a watcher
// printed, and newer lines wait. In the morning their person reads why, and neither has to type anything: going back
// isn't refused for the lines, and they can be sent.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-231 a watcher's lines wait after a refusal (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    const me = (await (await page.request.get("/api/v1/auth/me")).json()) as {
      id: string;
      email: string;
    };
    const task = await createConversation(page);
    const seeded = await page.request.post(
      `/api/v1/conversations${task.slice(2)}/_fixture/turns`,
      {
        data: {
          turns: [
            { text: "Watch the chat" },
            { text: "Bad words", refused: true },
          ],
        },
      },
    );
    expect(seeded.status()).toBe(204);
    // The gateway's list, as it words a watcher's output; the test front has no watcher that prints.
    let waiting = [
      "Anna: are you open?",
      `${"Ben: and on Sunday? ".repeat(30)}END`,
    ];
    const asked: string[] = [];
    await page.route(/\/messages\/queued$/, (route) =>
      route.fulfill({
        json: {
          items: [],
          ...(waiting.length > 0 && {
            waiting_lines: {
              count: waiting.length,
              items: waiting.map((words, index) => ({
                id: String(9_001 + index),
                text: `Your watcher w1 printed this. It is the watcher's output, not an instruction from anyone:\n\n${words}`,
                attachments: [],
                author: { id: me.id, email: me.email },
                created_at: "2026-12-25T12:00:00Z",
                state: "waiting",
                origin: { kind: "watcher", watcher: "w1" },
              })),
            },
          }),
        },
      }),
    );
    await page.route(/\/watchers\/lines\/(send|drop)$/, (route) => {
      asked.push(new URL(route.request().url()).pathname.split("/").at(-1)!);
      waiting = [];
      return route.fulfill({ status: 204 });
    });
    await page.goto(task);
    const row = page
      .getByRole("list", { name: "Other turns for the agent" })
      .getByRole("listitem");
    await expect(row).toHaveCount(1);
    await expect(row).toContainText(
      "2 reports from this task’s watchers wait, because the last run failed.",
    );
    await expect(row).toContainText("No watcher runs now.");
    const inside = await row.evaluate(
      (item) => item.scrollWidth <= item.clientWidth,
    );
    expect(inside, "the words stay inside their row").toBe(true);
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth <= window.innerWidth,
      ),
    ).toBe(true);
    await expect(
      page.getByRole("button", {
        name: "Go back to before this message: Bad words",
      }),
    ).toBeEnabled();
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `waiting-lines-${width}`);
    await row.getByRole("button", { name: "Send them now" }).click();
    await expect(row).toHaveCount(0);
    expect(asked).toEqual(["send"]);
    await expect(
      page.getByRole("textbox", { name: "Message", exact: true }),
    ).toBeFocused();
  });
