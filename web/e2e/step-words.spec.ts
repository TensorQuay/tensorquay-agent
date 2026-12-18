import { readFileSync } from "node:fs";

import { openCard } from "./cards";
import { capture } from "./evidence";
import { ADD_TEST, EDIT_TEST } from "./front/stream.mjs";
import { createConversation, signIn } from "./session";
import { expect, test, type Page } from "./test";

const words = (language: string) =>
  (
    JSON.parse(
      readFileSync(
        new URL(`../src/i18n/locales/${language}.json`, import.meta.url),
        "utf8",
      ),
    ) as { messages: Record<string, string> }
  ).messages;
const KEYS = Object.keys(words("en"));
type Keyed = typeof window & { rawKeys: string[] };

/** Notes every message key that shows on the page from now on, however briefly: as text, a name or a tooltip. */
async function watchForKeys(page: Page) {
  await page.addInitScript((all) => {
    const keys = new Set(all);
    const seen = new Set<string>();
    (window as Keyed).rawKeys = [];
    const note = (text: string | null) => {
      for (const word of text?.match(/[A-Za-z]+(?:[._][A-Za-z0-9]+)+/g) ?? [])
        if (keys.has(word) && !seen.has(word)) {
          seen.add(word);
          (window as Keyed).rawKeys.push(word);
        }
    };
    const read = (node: Node) => {
      if (node instanceof Text) note(node.data);
      if (!(node instanceof Element) || node.matches("script, style")) return;
      for (const name of ["aria-label", "title", "placeholder"])
        note(node.getAttribute(name));
      for (const child of node.childNodes) read(child);
    };
    new MutationObserver((changes) => {
      for (const change of changes) {
        if (change.type === "childList") change.addedNodes.forEach(read);
        else read(change.target);
      }
    }).observe(document, {
      subtree: true,
      childList: true,
      characterData: true,
      attributes: true,
      attributeFilter: ["aria-label", "title", "placeholder"],
    });
  }, KEYS);
}
const rawKeys = (page: Page) => page.evaluate(() => (window as Keyed).rawKeys);

const PROMPTS = [
  "Summarize the workspace.",
  ADD_TEST,
  EDIT_TEST,
  "Fail the save with git_push_rejected",
  "Fail the helper with member_limit: 5 of 5",
  'Fail the helper with unknown_reference: unknown reference: profile "figures"',
];

/** A finished task with every kind of step the fake front plays, a refused save and a helper that couldn't start. */
async function finishedTask(page: Page, language: string) {
  await signIn(page);
  await page.addInitScript(
    (code) => localStorage.setItem("tensorquay-language", code),
    language,
  );
  const url = await createConversation(page);
  await page.goto(url);
  const input = page.locator("textarea").first();
  for (const [n, prompt] of PROMPTS.entries()) {
    await input.fill(prompt);
    await input.press("Enter");
    await expect(page.locator(".activity-group")).toHaveCount(n + 1);
    await expect(page.locator(".activity-live")).toHaveCount(0);
    // Ended: the next message starts a run of its own instead of waiting behind this one.
    await expect(page.locator(".activity-heading").nth(n)).toBeVisible();
  }
  return url;
}

/** Opens every group and the first steps' cards of a finished task. */
async function openEverything(page: Page) {
  const groups = page.locator(".activity-group > .activity-toggle");
  await expect(groups).toHaveCount(PROMPTS.length);
  for (const group of await groups.all()) await openCard(group);
  const lines = page.locator(".activity-line > .activity-toggle");
  for (const line of await lines.all()) await openCard(line);
  await expect(page.locator(".skeleton")).toHaveCount(0);
}

/** The files panel, opened by its own name in the page's language. */
async function openFiles(page: Page, said: Record<string, string>) {
  const name = said["files.title"] ?? "";
  const toggle = page.getByRole("button", { name, exact: true }).first();
  if ((await toggle.getAttribute("aria-expanded")) !== "true")
    await toggle.click();
  const panel = page.getByRole("complementary", { name });
  await expect(panel).toBeVisible();
  return panel;
}

/** The English of a refused save, which only the script with the steps' words holds. */
const MARK = "it may have newer changes of its own";

/** Holds each script with the steps' words back, or fails it, the first time it is asked for; which were met. */
async function wordsScript(page: Page, act: "late" | "fail") {
  const met = new Set<string>();
  await page.route("**/*.js", async (route) => {
    const response = await route.fetch();
    const body = await response.text();
    const url = route.request().url();
    if (!body.includes(MARK) || met.has(url))
      return route.fulfill({ response, body });
    met.add(url);
    if (act === "fail") return route.abort();
    await new Promise((resolve) => setTimeout(resolve, 1_500));
    return route.fulfill({ response, body });
  });
  return met;
}

// WEB-E2E-174 (18.5.1, WEB-U-014's headroom): the steps' words load with the turns, not with the page. In a finished
// task with every kind of step, a refused save and helpers that couldn't start, and in the files panel, no message key
// ever shows in place of its words, on the first use and when their script comes late.
for (const language of ["en", "th"])
  test(`WEB-E2E-174 a finished task's steps, files and failures read in words (${language})`, async ({
    page,
  }) => {
    await watchForKeys(page);
    const url = await finishedTask(page, language);
    expect(await rawKeys(page), "while the task ran").toEqual([]);
    const met = await wordsScript(page, "late");
    await page.goto(url);
    await openEverything(page);
    expect(met.size, "the words' script came late").toBeGreaterThan(0);
    const said = words(language);
    const hints = page.locator("p.activity-next");
    for (const text of [
      said["activity.pushRejected"],
      said["activity.teamMemberLimit"],
      said["activity.teamNoProfile"]?.replace("{name}", "figures"),
    ])
      await expect(
        hints.filter({ hasText: text ?? "no such message" }),
      ).toHaveCount(1);
    await capture(page, `step-words-${language}`);
    const panel = await openFiles(page, said);
    const tabs = panel.getByRole("tab");
    // Its own code loads now too: no tab shows before it.
    await expect(tabs.first()).toBeVisible();
    expect(await tabs.count()).toBeGreaterThan(1);
    for (const tab of await tabs.all()) {
      await tab.click();
      await expect(tab).toHaveAttribute("aria-selected", "true");
      await expect(panel.locator(".skeleton")).toHaveCount(0);
    }
    await capture(page, `step-words-files-${language}`);
    expect(await rawKeys(page)).toEqual([]);
  });

// A browser that couldn't fetch the script once (a short break in the network) asks again by itself.
test("WEB-E2E-174 the steps' words come after their script failed once", async ({
  page,
}) => {
  await watchForKeys(page);
  const url = await finishedTask(page, "en");
  const failed: string[] = [];
  page.on("requestfailed", (request) => failed.push(request.url()));
  const met = await wordsScript(page, "fail");
  await page.goto(url);
  await openEverything(page);
  expect(met.size).toBeGreaterThan(0);
  expect(failed).toEqual(expect.arrayContaining([...met]));
  await expect(page.locator("p.activity-next")).toHaveCount(3);
  await expect(page.locator("p.activity-next").first()).toContainText(MARK);
  expect(await rawKeys(page)).toEqual([]);
});
