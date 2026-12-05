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

// WEB-E2E-155: Send now on the real stack. The queue fixture's "Hold until Send now" task runs a long command in its
// environment; a message sent meanwhile waits; Send now stops the run, and the message goes out as the next turn,
// which the model answers (the fixture's second reply, reached only if the stopped turn stays in the history).
test("WEB-E2E-155 Send now stops the run and the waiting message goes out at once", async ({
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
    await expect(input).toHaveValue("");

    await page.getByRole("button", { name: "Send now", exact: true }).click();
    await expect(
      page.getByRole("article", { name: "Your message" }).last(),
    ).toHaveText(sent, { timeout: afterStart(30_000) });
    await expect(waiting).toHaveCount(0);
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
