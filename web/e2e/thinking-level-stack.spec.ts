import { randomUUID } from "node:crypto";

import { expect, test, type Page } from "@playwright/test";

import { afterStart, budget as startBudget } from "./stack-start";
import { bootstrap } from "./ux/flow";

// WEB-E2E-221 (ADR-0047): on the real stack the Thinking level a person picks reaches the model as each protocol takes
// it. Four routes on the scripted model, one per way a level is sent: Responses (`reasoning.effort`), Chat Completions
// (the route's own field), Messages thinking adaptively (`output_config.effort`) and Messages with a budget per level
// (`thinking.budget_tokens`). Each route's reply quotes that field of the request it answered (TK-U-056,
// crates/tqa-testkit/scenarios/reply-cut.json), so the agent's answer says what reached the model: High on New task
// for the first run, then Low from the task's header for the next. Runs in the reply-cut suite, whose scenario holds
// those replies.
test.skip(!process.env.TQA_STACK_URL, "Requires the owned reply-cut stack");

const LEVELS = {
  allowed: ["low", "medium", "high"],
  default: "medium",
};

const CASES = [
  {
    route: "level-responses",
    label: "Level Responses",
    phrase: "Which level reached Responses",
    route_fields: {
      protocol: "openai_responses",
      reasoning: { field: "reasoning_effort", ...LEVELS },
    },
    high: "Responses received high.",
    low: "Responses received low.",
  },
  {
    route: "level-chat",
    label: "Level Chat",
    phrase: "Which level reached Chat",
    route_fields: {
      protocol: "openai_chat",
      reasoning: { field: "reasoning_effort", ...LEVELS },
    },
    high: "Chat received high.",
    low: "Chat received low.",
  },
  {
    route: "level-adaptive",
    label: "Level Adaptive",
    phrase: "Which level reached adaptive Messages",
    route_fields: {
      protocol: "anthropic_messages",
      max_output: 8192,
      reasoning: { field: "effort", ...LEVELS },
    },
    high: "Messages received high.",
    low: "Messages received low.",
  },
  {
    route: "level-budgets",
    label: "Level Budgets",
    phrase: "Which level reached budgeted Messages",
    route_fields: {
      protocol: "anthropic_messages",
      max_output: 8192,
      reasoning: {
        field: "effort",
        ...LEVELS,
        budget_tokens: { low: 1024, medium: 2048, high: 4096 },
      },
    },
    high: "Messages thought with 4096 tokens.",
    low: "Messages thought with 1024 tokens.",
  },
];

/** The stack's own route's connection, which the four routes share: the scripted model and its key. */
const CONNECTION = [
  "base_url",
  "auth",
  "key_ref",
  "context_window",
  "native_tools",
];

/** The headers of a write: the page's origin and a fresh idempotency key. */
const writing = (page: Page) => ({
  Origin: new URL(page.url()).origin,
  "Idempotency-Key": randomUUID(),
});

/** Adds `route` to the routes a shared key may serve, keeping the ones it already has (the key's own version). */
async function allowKey(page: Page, keyRef: string, route: string) {
  const listed = await page.request.get("/api/v1/admin/secrets");
  expect(listed.ok(), `shared keys: ${listed.status()}`).toBe(true);
  const { items } = (await listed.json()) as {
    items: {
      ref: string;
      version: number;
      consumers?: { kind: string; name: string }[];
    }[];
  };
  const key = items.find((item) => item.ref === keyRef);
  expect(key, `the shared key ${keyRef}`).toBeDefined();
  const bound = await page.request.put(
    `/api/v1/admin/secrets/${encodeURIComponent(keyRef.replace(/^secrets\//, ""))}/consumers`,
    {
      headers: writing(page),
      data: {
        consumers: [...(key?.consumers ?? []), { kind: "route", name: route }],
        version: key?.version,
      },
    },
  );
  expect(
    bound.ok(),
    `allow ${keyRef} for ${route}: ${bound.status()} ${bound.ok() ? "" : await bound.text()}`,
  ).toBe(true);
}

async function addRoute(
  page: Page,
  name: string,
  label: string,
  fields: Record<string, unknown>,
) {
  const routes = (await (
    await page.request.get("/api/v1/admin/routes")
  ).json()) as { items: Record<string, unknown>[] };
  const local = routes.items.find((item) => item.name === "local") ?? {};
  const connection = Object.fromEntries(
    Object.entries(local).filter(([key]) => CONNECTION.includes(key)),
  );
  if (typeof connection.key_ref === "string")
    await allowKey(page, connection.key_ref, name);
  const response = await page.request.put(`/api/v1/admin/routes/${name}`, {
    data: { ...connection, model: "fixture", display_name: label, ...fields },
    headers: writing(page),
  });
  expect(
    response.ok(),
    `PUT route ${name}: ${response.status()} ${await response.text()}`,
  ).toBe(true);
}

const header = (page: Page) =>
  page.getByRole("region", { name: "Task header" });

async function chooseLevel(page: Page, level: "High" | "Low") {
  await header(page)
    .getByRole("button", { name: /^Thinking: / })
    .click();
  await page
    .getByRole("menu", { name: "Thinking" })
    .getByRole("menuitemradio", { name: level })
    .click();
  await expect(
    header(page).getByRole("button", { name: /^Thinking: / }),
  ).toContainText(level);
}

async function send(page: Page, text: string) {
  const message = page.getByLabel("Message", { exact: true });
  await message.fill(text);
  await message.press("Enter");
}

/** The agent's answers so far reach `count`, the run is done, and the last one reads `words`. */
async function answered(page: Page, count: number, words: string) {
  const answers = page.locator(".assistant-text");
  await expect(answers).toHaveCount(count, { timeout: afterStart(60_000) });
  await expect(page.getByLabel("Run status")).toHaveText(/^Done/);
  await expect(answers.last()).toHaveText(words);
}

test("WEB-E2E-221 the level a person picks reaches the model as each protocol takes it", async ({
  page,
}) => {
  test.setTimeout(startBudget(CASES.length, 240_000));
  await page.setViewportSize({ width: 1440, height: 900 });
  await bootstrap(page);
  for (const item of CASES)
    await addRoute(page, item.route, item.label, item.route_fields);

  for (const item of CASES) {
    await test.step(item.label, async () => {
      // New task: this route, and High in place of its default.
      await page.goto("/");
      await header(page)
        .getByRole("button", { name: /^Model: / })
        .click();
      await page
        .getByRole("menuitemradio", { name: new RegExp(`^${item.label}`) })
        .click();
      await chooseLevel(page, "High");
      await send(page, `${item.phrase}?`);
      await expect(page).toHaveURL(/\/c\/[0-9a-f-]{36}$/);
      await answered(page, 1, item.high);

      // The task's header: Low for the next message.
      await chooseLevel(page, "Low");
      await send(page, "And now?");
      await answered(page, 2, item.low);
    });
  }
});
