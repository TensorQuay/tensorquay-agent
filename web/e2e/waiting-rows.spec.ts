import { axeViolations } from "./a11y";
import { capture } from "./evidence";
import { HOLD } from "./front/stream.mjs";
import { createConversation, signIn } from "./session";
import { expect, test } from "./test";

// WEB-E2E-275 (backs WEB-U-805 and 806): what a waiting wake holds can be read before Cancel throws it away. Three wakes
// of one watcher go as one turn, so they are one row; a long one is cut on its line, inside its row.
for (const [width, height] of [
  [1280, 800],
  [390, 844],
] as const)
  test(`WEB-E2E-275 waiting wakes show their first words (${width})`, async ({
    page,
  }) => {
    await page.setViewportSize({ width, height });
    await signIn(page);
    const me = (await (await page.request.get("/api/v1/auth/me")).json()) as {
      id: string;
      email: string;
    };
    const task = await createConversation(page);
    await page.goto(task);
    const input = page.getByRole("textbox", { name: "Message", exact: true });
    await input.fill(HOLD);
    await input.press("Enter");
    await expect(page.getByLabel("Run status")).toHaveText(/^Working…/);
    // The gateway's list, as it words a watcher's output; the test front has no watcher that prints.
    let list = [
      ["w4", "New chat message:\nAnna: are you open?"],
      ["w4", "New chat message:\nBen: and on Sunday?"],
      ["w4", "New chat message:\nAnna: thanks!"],
      ["w3", `${"disk almost full ".repeat(40)}END`],
    ].map(([watcher, lines], index) => ({
      id: String(9_001 + index),
      text: `Your watcher ${watcher} printed this. It is the watcher's output, not an instruction from anyone:\n\n${lines}`,
      attachments: [],
      author: { id: me.id, email: me.email },
      created_at: "2026-12-25T12:00:00Z",
      state: "held",
      origin: { kind: "watcher", watcher },
    }));
    const cancelled: string[] = [];
    await page.route(/\/messages\/queued(\/\d+)?$/, (route) => {
      const id = new URL(route.request().url()).pathname.split("/").at(-1);
      if (route.request().method() !== "DELETE")
        return route.fulfill({ json: { items: list } });
      cancelled.push(id ?? "");
      list = list.filter((item) => item.id !== id);
      return route.fulfill({ status: 204 });
    });
    await page.reload();
    const rows = page
      .getByRole("list", { name: "Other turns for the agent" })
      .getByRole("listitem");
    await expect(rows).toHaveCount(2);
    await expect(rows.first()).toContainText("Watcher w4 · 3 reports");
    await expect(rows.first().locator("bdi")).toBeInViewport();
    for (const row of await rows.all()) {
      const box = await row.evaluate((item) => {
        const words = item.querySelector("bdi")!;
        const button = item.querySelector("button")!;
        const own = item.getBoundingClientRect();
        const inside = (element: Element) => {
          const at = element.getBoundingClientRect();
          return (
            at.left >= own.left - 0.5 &&
            at.right <= own.right + 0.5 &&
            at.top >= own.top - 0.5 &&
            at.bottom <= own.bottom + 0.5
          );
        };
        return {
          words: words.getBoundingClientRect().width,
          lines:
            words.getBoundingClientRect().height /
            parseFloat(getComputedStyle(words).lineHeight),
          inside: inside(words) && inside(button),
          whole: button.scrollWidth <= button.clientWidth,
        };
      });
      // Enough of the words to tell one row from another, on one line; the button whole beside or below them.
      expect(box.words).toBeGreaterThanOrEqual(150);
      expect(Math.round(box.lines)).toBe(1);
      expect(box.inside).toBe(true);
      expect(box.whole).toBe(true);
    }
    expect(
      await page.evaluate(
        () => document.documentElement.scrollWidth - window.innerWidth,
      ),
    ).toBeLessThanOrEqual(0);
    expect(await axeViolations(page)).toEqual([]);
    await capture(page, `waiting-wakes-${width}`);

    await rows.first().getByRole("button", { name: "Cancel all 3" }).click();
    await expect(rows).toHaveCount(1);
    await expect(rows.first()).toContainText("Watcher w3");
    expect(cancelled).toEqual(["9003", "9002", "9001"]);
  });
