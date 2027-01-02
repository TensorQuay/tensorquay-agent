import { expect, test, type Page } from "@playwright/test";

import { box, done, mine, say, status, task, writing } from "./everyday";
import { afterStart, budget, scaled } from "./stack-start";
import { signedIn } from "./ux/flow";

// WEB-E2E-340 to 342 on the protocols suite's stack: every model there answers through a server that has bad moments
// (deploy/tests/faulty_model.py), over Chat Completions, Messages and Responses. What each model was sent is checked by
// the driver afterwards (deploy/tests/demo_protocols.py).
test.skip(
  process.env.TQA_STACK_SUITE !== "protocols",
  "Requires the protocols stack suite",
);

const PROTOCOLS = ["chat", "messages", "responses"] as const;
type Protocol = (typeof PROTOCOLS)[number];
const label = (story: string, protocol: Protocol) =>
  `${story} ${protocol.charAt(0).toUpperCase()}${protocol.slice(1)}`;
const answers = (page: Page) => page.locator(".assistant-text");
const lastStep = (page: Page) =>
  page
    .getByRole("group", { name: "Activity" })
    .last()
    .getByRole("button", { name: /Worked for/ });

type Event = { type: string; call_id?: string };
async function events(page: Page, id: string) {
  const response = await page.request.get(
    `/api/v1/conversations/${id}/events?limit=1000`,
  );
  expect(response.ok()).toBe(true);
  return ((await response.json()) as { items: { event?: Event }[] }).items
    .flatMap(({ event }) => (event ? [event] : []))
    .map(({ type }) => type);
}

/** The run is done, and the task holds `count` answers, the last of them exactly `words`: nothing of a broken try. */
async function answered(page: Page, count: number, words: string) {
  await expect(answers(page).last()).toHaveText(words, {
    timeout: afterStart(90_000),
  });
  await done(page);
  await expect(answers(page)).toHaveCount(count);
}

for (const protocol of PROTOCOLS)
  test(`WEB-E2E-340 over ${protocol}: a line that breaks, a slow, an overloaded and an absent server`, async ({
    page,
    baseURL,
  }) => {
    test.setTimeout(budget(1, 540_000));
    if (!baseURL) throw new Error("The driver must supply the stack origin");
    await signedIn(page);
    const id = await task(
      page,
      baseURL,
      `Bad moments over ${protocol}`,
      `bad-${protocol}`,
    );

    await test.step("the line breaks in the middle of the answer", async () => {
      await say(
        page,
        "Bad moments. Lose the line in the middle of your answer.",
      );
      await answered(
        page,
        1,
        "Here is the first half of the answer, and here is the second half.",
      );
      await expect(lastStep(page)).toContainText(
        "the model's answer was cut off, retried once",
      );
    });

    await test.step("the line breaks in the middle of a command: it runs once", async () => {
      await say(page, "Lose the line in the middle of a command.");
      await answered(page, 2, "The command ran.");
      await expect(lastStep(page)).toContainText(
        "the model's answer was cut off, retried once",
      );
      const seen = await events(page, id);
      expect(seen.filter((type) => type === "tool.call")).toHaveLength(1);
    });

    await test.step("a slow server: what it has said so far is there while it goes on", async () => {
      await say(page, "Answer slowly.");
      // Words that still come stand in the working step; they become the answer at its end.
      const transcript = page.getByTestId("transcript");
      await expect(transcript).toContainText("This comes slowly,", {
        timeout: scaled(60_000),
      });
      await expect(transcript).not.toContainText("to its end.");
      await expect(status(page)).toHaveText(/^Working/);
      await answered(page, 3, "This comes slowly, piece by piece, to its end.");
      await expect(page.getByText(/the model was slow/)).toHaveCount(0);
    });

    await test.step("an overloaded server (529)", async () => {
      await say(page, "Be overloaded for a moment.");
      await answered(page, 4, "I waited for the overloaded server.");
      await expect(lastStep(page)).toContainText(
        "the model server had an error, retried once",
      );
    });

    await test.step("a server that is away and says for how long (503)", async () => {
      await say(page, "Be away for a moment.");
      await answered(page, 5, "I waited for the server that was away.");
      await expect(lastStep(page)).toContainText(
        "the model server was unavailable, retried once",
      );
    });

    await test.step("a server that stays overloaded: the run ends in plain words, and the next message goes", async () => {
      await say(page, "Stay overloaded.");
      // The header says it in our words; the turn's end quotes the server's and says what helps.
      await expect(status(page)).toHaveText(
        "Failed: The model server had an error or was overloaded",
        // A busy server is waited for, two minutes in all (CORE-E-092).
        { timeout: scaled(180_000) },
      );
      const outcome = page.locator(".turn-outcome").last();
      await expect(outcome).toContainText("The provider said: Overloaded");
      await expect(outcome).toContainText(
        "Try again in a few minutes, or choose another model.",
      );
      await say(page, "Please try again.");
      await answered(page, 6, "Now the server answers again.");
    });

    // The same after a reload: each answer once, whole, and no half of the broken one.
    await page.reload();
    await expect(answers(page)).toHaveCount(6);
    await expect(page.getByText(/Here is the first half/)).toHaveCount(1);
    await expect(mine(page)).toHaveCount(7);
  });

/** One small picture, 2 x 2 px. */
const PICTURE = Buffer.from(
  "iVBORw0KGgoAAAANSUhEUgAAAAIAAAACCAIAAAD91JpzAAAAEElEQVR4nGPYkKAARAwQCgAjjgTBtB5qHQAAAABJRU5ErkJggg==",
  "base64",
);
// Each protocol follows each of the others once (demo_protocols.CHAIN).
const CHAIN: Protocol[] = [
  "chat",
  "messages",
  "responses",
  "chat",
  "responses",
  "messages",
  "chat",
];

async function changeModel(page: Page, name: string) {
  const model = page
    .getByRole("region", { name: "Task header" })
    .getByRole("button", { name: /^Model: / });
  await model.click();
  await page
    .getByRole("menuitemradio", { name: new RegExp(`^${name}`) })
    .click();
  await expect(model).toContainText(name);
}

test("WEB-E2E-341 the model is changed over every pair of protocols, with a picture and commands in the task", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 600_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  await task(page, baseURL, "Every model in turn", "pair-chat");
  for (const [at, protocol] of CHAIN.entries())
    await test.step(`message ${String(at + 1)} over ${protocol}`, async () => {
      if (at > 0) await changeModel(page, label("Pair", protocol));
      // A picture over each protocol (demo_protocols.PICTURES): a model sees it in its message's own run.
      if (at < PROTOCOLS.length)
        await page.getByLabel("Choose files to attach").setInputFiles({
          name: `chair-${String(at + 1)}.png`,
          mimeType: "image/png",
          buffer: PICTURE,
        });
      await box(page).fill(
        at === 0
          ? "Every model in turn: here is a chair. Write each step down."
          : `Go on with step ${String(at + 1)}.`,
      );
      // Until a file is there, Enter sends nothing and the page says why ("Waiting for uploads to finish").
      await expect(
        page.getByRole("button", { name: "Send", exact: true }),
      ).toBeEnabled();
      await box(page).press("Enter");
      await answered(page, at + 1, `Step ${String(at + 1)} is written down.`);
    });
  // Nobody was unavailable: the person changed the model.
  await expect(page.getByText(/unavailable/)).toHaveCount(0);
  await page.reload();
  await expect(answers(page)).toHaveCount(CHAIN.length);
});

test("WEB-E2E-342 an engine changes the model at every step of a run, over three protocols", async ({
  page,
  baseURL,
}) => {
  test.setTimeout(budget(1, 300_000));
  if (!baseURL) throw new Error("The driver must supply the stack origin");
  await signedIn(page);
  const made = await page.request.post("/api/v1/profiles", {
    headers: writing(baseURL),
    data: {
      name: "switched",
      display_name: "Switched",
      decision_engine: "switcher",
    },
  });
  expect(made.status()).toBe(201);
  const profile = (await made.json()) as { id: string };
  const created = await page.request.post("/api/v1/conversations", {
    headers: writing(baseURL),
    data: {
      title: "An engine chooses",
      model_route: "engine-chat",
      profile: profile.id,
    },
  });
  expect(created.status()).toBe(201);
  const { id } = (await created.json()) as { id: string };
  await page.goto(`/c/${id}`);
  await expect(box(page)).toBeEnabled();
  await say(page, "An engine chooses the model for each step.");
  await answered(page, 1, "Three models worked on this.");
  // The engine chose; no model was unavailable, and the page doesn't say so.
  await expect(page.getByText(/unavailable/)).toHaveCount(0);
  expect(
    (await events(page, id)).filter((type) => type === "tool.call"),
  ).toHaveLength(2);
});
