import { expect, test } from "@playwright/test";

import { clearTasks, release } from "./queue-stack";
import { afterStart, budget } from "./stack-start";
import { bootstrap, signIn } from "./ux/flow";

test.skip(
  !process.env.TQA_STACK_URL,
  "Requires the owned one-slot admission stack",
);
test.beforeAll(async ({ browser, baseURL }) => {
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  const page = await browser.newPage({ baseURL });
  try {
    await bootstrap(page);
  } finally {
    await page.close();
  }
});

// WEB-E2E-155: Stop and send now on the real stack (Send now until the waiting block of 18.6.0). The queue fixture's
// "Hold until Send now" task runs a long command in its environment; a message sent meanwhile waits in the block; Stop
// and send now stops the run, says so, and the message goes out as the next turn, which the model answers (the
// fixture's second reply, reached only if the stopped turn stays in the history).
test("WEB-E2E-155 Stop and send now stops the run and the waiting message goes out at once", async ({
  page,
}) => {
  test.setTimeout(budget(2, 90_000));
  await signIn(page);
  await clearTasks(page);
  const input = page.getByRole("textbox", { name: "Message" });
  const waiting = page.getByRole("list", {
    name: "Messages waiting for the agent",
  });
  const sent = "Send this now: what changed?";
  try {
    await input.fill("Hold until Send now, then answer what I send.");
    await input.press("Enter");
    // The command is running in the environment: the run is busy until it is stopped.
    await expect(page.getByText(/sleep 300/).first()).toBeVisible({
      timeout: afterStart(30_000),
    });
    await expect(page.getByLabel("Run status")).toHaveText(/^Working…/);
    await input.fill(sent);
    await page.getByRole("button", { name: "Send after this" }).click();
    await expect(waiting).toContainText(sent);
    await expect(
      page.getByRole("region", { name: "Waiting to send" }),
    ).toBeVisible();
    await expect(input).toHaveValue("");

    await page
      .getByRole("button", { name: "Stop and send now", exact: true })
      .click();
    await expect(
      page.getByRole("article", { name: "Your message" }).last(),
    ).toHaveText(sent, { timeout: afterStart(30_000) });
    await expect(waiting).toHaveCount(0);
    // The run was really stopped, and the line after the button says so (WEB-U-648).
    await expect(
      page.getByText(
        "Stopped the agent and sent your waiting messages as one. What it had done is kept.",
      ),
    ).toBeVisible({ timeout: afterStart(30_000) });
    await expect(
      page.getByText("The message sent now reached the agent."),
    ).toBeVisible({ timeout: afterStart(30_000) });
    await expect(page.getByLabel("Run status")).toHaveText(/^Done/, {
      timeout: afterStart(30_000),
    });

    // The gateway lists the message as sent, not dropped, and the page reloads to the same two turns.
    const task = new URL(page.url()).pathname.split("/").at(-1) ?? "";
    const queued = await page.request.get(
      `/api/v1/conversations/${task}/messages/queued`,
    );
    expect(queued.status()).toBe(200);
    const { items } = (await queued.json()) as {
      items: { state: string }[];
    };
    expect(items.map((item) => item.state)).toEqual(["sent"]);
    await page.reload();
    await expect(
      page.getByRole("article", { name: "Your message" }),
    ).toHaveCount(2);
    await expect(
      page.getByText("The message sent now reached the agent."),
    ).toBeVisible();
  } finally {
    await release(page);
  }
});

// WEB-E2E-198: the waiting block on the real stack. Two messages wait behind the fixture's held run; one is removed with
// ✕ and the other is edited and sent again; Stop and send now stops the run, and the agent's next turn holds the kept
// and the edited message, joined by a blank line, never the removed one; the stopped run's work stays in the history.
test("WEB-E2E-198 the waiting block: ✕, an edit and Stop and send now on the real stack", async ({
  page,
}) => {
  test.setTimeout(budget(2, 90_000));
  await signIn(page);
  await clearTasks(page);
  const input = page.getByRole("textbox", { name: "Message" });
  const block = page.getByRole("region", { name: "Waiting to send" });
  const waiting = page.getByRole("list", {
    name: "Messages waiting for the agent",
  });
  const kept = "Keep this one: list the changes.";
  const removed = "Remove this one: delete everything.";
  const typo = "And summarise them in one lnie.";
  const edited = "And summarise them in one line.";
  try {
    await input.fill("Hold until Send now, then answer what I send.");
    await input.press("Enter");
    await expect(page.getByText(/sleep 300/).first()).toBeVisible({
      timeout: afterStart(30_000),
    });
    for (const text of [kept, removed, typo]) {
      await input.fill(text);
      await input.press("Enter");
      await expect(waiting).toContainText(text);
    }
    await expect(waiting.getByRole("listitem")).toHaveText([
      kept,
      removed,
      typo,
    ]);

    // ✕ removes one; the others stay, in order.
    await waiting.getByRole("button", { name: `Remove: ${removed}` }).click();
    await expect(waiting.getByRole("listitem")).toHaveText([kept, typo]);

    // A click puts one in the box; it waits, marked, until the edit is sent, which then waits at the end.
    await waiting.getByRole("button", { name: `Edit: ${typo}` }).click();
    await expect(input).toHaveValue(typo);
    await expect(input).toBeFocused();
    await expect(
      waiting.getByRole("listitem").filter({ hasText: "Being edited" }),
    ).toHaveCount(1);
    await input.fill(edited);
    await input.press("Enter");
    await expect(waiting.getByRole("listitem")).toHaveText([kept, edited]);

    await block
      .getByRole("button", { name: "Stop and send now", exact: true })
      .click();
    // One turn, the two joined by a blank line: one "Your message" with both, never the removed one or the typo.
    const turn = page.getByRole("article", { name: "Your message" }).last();
    await expect(turn).toContainText(kept, { timeout: afterStart(30_000) });
    await expect(turn).toContainText(edited);
    expect(await turn.locator(".message-text").innerText()).toBe(
      `${kept}\n\n${edited}`,
    );
    await expect(page.getByText(removed)).toHaveCount(0);
    await expect(page.getByText(typo)).toHaveCount(0);
    await expect(block).toHaveCount(0);
    await expect(
      page.getByText("The message sent now reached the agent."),
    ).toBeVisible({ timeout: afterStart(30_000) });

    // The gateway agrees: the kept and the edited went out, the removed one and the typo were cancelled (not listed).
    const task = new URL(page.url()).pathname.split("/").at(-1) ?? "";
    const queued = await page.request.get(
      `/api/v1/conversations/${task}/messages/queued`,
    );
    expect(queued.status()).toBe(200);
    const { items } = (await queued.json()) as {
      items: { text: string; state: string }[];
    };
    expect(items.map((item) => [item.text, item.state]).sort()).toEqual(
      [
        [edited, "sent"],
        [kept, "sent"],
      ].sort(),
    );
    // The stopped run's work is kept: its command is still in the history after a reload.
    await page.reload();
    await expect(page.getByText(/sleep 300/).first()).toBeVisible();
    await expect(
      page.getByRole("article", { name: "Your message" }),
    ).toHaveCount(2);
  } finally {
    await release(page);
  }
});
