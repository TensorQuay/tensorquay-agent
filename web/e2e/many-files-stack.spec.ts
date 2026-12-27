import { randomUUID } from "node:crypto";

import { expect, test } from "@playwright/test";

import { openFilesPanel } from "./files-panel";
import { afterStart, budget } from "./stack-start";
import { bootstrap } from "./ux/flow";

test.skip(!process.env.TQA_STACK_URL, "Requires the owned files demo stack");

// Found on 27 December 2026: the changes of a run that wrote thousands of small files were never read on a microVM, and
// the answer said "No files changed".
test("WEB-E2E-281 a run that writes a thousand small files shows them", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(2, 240_000));
  const headers = () => ({
    "Idempotency-Key": randomUUID(),
    Origin: baseURL ?? "",
  });
  await bootstrap(page);
  const created = await page.request.post("/api/v1/conversations", {
    headers: headers(),
    data: { title: "Many small files", model_route: "local" },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  await page.goto(`/c/${id}`);
  const sent = await page.request.post(`/api/v1/conversations/${id}/messages`, {
    headers: headers(),
    data: { text: "Many small files.", attachments: [] },
  });
  expect(sent.ok()).toBe(true);
  await expect(page.getByText("Wrote a thousand small files.")).toBeVisible({
    timeout: afterStart(120_000),
  });
  await expect(page.getByText(/^1\D?000 files changed$/)).toBeVisible({
    timeout: 60_000,
  });
  await expect(page.getByText("No files changed")).toHaveCount(0);
  const panel = await openFilesPanel(page);
  await panel.getByRole("tab", { name: "Changes" }).click();
  await expect(
    panel.getByRole("list", { name: "Changed files" }).getByRole("listitem"),
  ).toHaveCount(1_000);
});
