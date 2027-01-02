// E2E-OPS-001's browser half: one step on the real stack's pages, as a signed-in person, for sandboxes_stack.py's
// `page` case (the Sandboxes page design note). Its one argument is JSON:
//   {"origin", "cookies": [{name, value}], "out": folder, "step": "read", "path", "name", "widths": [1280, 390], "unfold": true}  (unfold: opens what the task did first)
//   {"origin", "cookies", "out", "step": "say", "path", "name", "text", "answer", "seconds", "sees": [words]}  (sends it, waits for the
//    answer, opens what the task did and looks for the words)
//   {"origin", "cookies", "out", "step": "stop", "email"}  (Sandboxes: the row's menu, Stop now, Stop sandbox)
// It prints one JSON line: {"texts": {width: text}} for a read, {"said": text} for a stop,
// {"texts": text, "missing": [words]} for a message. Screenshots go to `out`
// as <name>-<width>.png. Light theme, reduced motion; a console error or a failed request fails the step, but not one that a change of the host's network cut (`cut`).
// A page that such a cut kept from loading shows a note outside `main`, with a link that loads it again: the step follows it
// once, as a person would, and names the page in `reloaded`. Without a cut, or a second time, the note is a problem.
import { createRequire } from "node:module";
import { join } from "node:path";

const require = createRequire(new URL("../../web/package.json", import.meta.url));
const { chromium } = require("@playwright/test");
const input = JSON.parse(process.argv[2]);
const browser = await chromium.launch();
const problems = [];
// What Chromium cut because Docker changed the host's network under the page (it adds and removes a sandbox's network as
// tasks start and stop): kept apart from the page's own errors, as web/e2e/queue-stack.ts does. The texts are read all the same.
const CUT = "net::ERR_NETWORK_CHANGED";
const cut = [];
const reloaded = [];
const NOT_LOADED = "#page-not-live";

/** Waits until the page has read its answer: its loading line is gone. */
const loaded = (page) => page.getByText(/^Loading/).first().waitFor({ state: "detached", timeout: 15000 }).catch(() => {});

/** The page's note that it didn't finish loading (web/src/shell/live-script.ts; after 10 s). */
async function noted(page, where) {
  await loaded(page);
  const note = page.locator(NOT_LOADED);
  if (await note.isVisible()) problems.push(`${where} didn't load: ${await note.innerText()}`);
}

/** Whether `url` is a question the page asks by itself, never to start an environment. */
const ifAwake = (url) => URL.canParse(url) && new URL(url).searchParams.get("if_awake") === "true";

async function open(width, path) {
  const context = await browser.newContext({ viewport: { width, height: 900 }, colorScheme: "light", reducedMotion: "reduce" });
  const { hostname } = new URL(input.origin);
  await context.addCookies(input.cookies.map((cookie) => ({ name: cookie.name, value: cookie.value, domain: hostname, path: "/" })));
  const page = await context.newPage();
  page.on("console", (message) => {
    // Its request is counted below.
    if (message.type() !== "error" || message.text() === `Failed to load resource: ${CUT}`) return;
    const { url } = message.location();
    if (ifAwake(url) && message.text().includes("status of 409")) return;
    problems.push(`console: ${message.text()} ${url}`);
  });
  // What the page asks by itself is answered 409 sandbox_not_ready while the environment is at rest (GW-I-660), and Chromium
  // writes that to the console. Any other refusal of such a question is a problem.
  page.on("response", async (response) => {
    if (response.status() !== 409 || !ifAwake(response.url())) return;
    const code = await response.json().then((body) => body?.error?.code ?? body?.code, () => "no answer to read");
    if (code !== "sandbox_not_ready") problems.push(`409 ${code}: ${response.url()}`);
  });
  // A link's prefetch the page drops when it moves on, or when the context closes, is aborted, not failed.
  page.on("requestfailed", (request) => {
    const why = request.failure()?.errorText;
    if (why === CUT) cut.push(request.url());
    else if (why !== "net::ERR_ABORTED") problems.push(`request failed: ${request.url()} ${why}`);
  });
  const before = cut.length;
  await page.goto(input.origin + path, { waitUntil: "networkidle" });
  if (cut.length > before) {
    await loaded(page);
    const note = page.locator(NOT_LOADED);
    if (await note.isVisible()) {
      reloaded.push(`${path} at ${width}`);
      await Promise.all([page.waitForEvent("load"), note.getByRole("link").click()]);
      await page.waitForLoadState("networkidle");
    }
  }
  return { context, page };
}

try {
  if (input.step === "read") {
    const texts = {};
    for (const width of input.widths ?? [1280, 390]) {
      const { context, page } = await open(width, input.path);
      await noted(page, `${input.name} at ${width}`);
      await page.waitForTimeout(500);
      // What the task did stands folded under "Worked for …".
      if (input.unfold) for (const steps of await page.getByRole("button", { name: /Worked for/ }).all()) await steps.click();
      texts[width] = await page.locator("main").innerText();
      const sideways = await page.evaluate(() => document.documentElement.scrollWidth - document.documentElement.clientWidth);
      if (sideways > 1) problems.push(`${input.name} at ${width}: ${sideways} px of sideways scroll`);
      await page.screenshot({ path: join(input.out, `${input.name}-${width}.png`), fullPage: true });
      await context.close();
    }
    console.log(JSON.stringify({ texts, problems, cut, reloaded }));
  } else if (input.step === "stop") {
    const { context, page } = await open(1280, "/settings/sandboxes");
    await page.getByRole("button", { name: `More actions for ${input.email}'s sandbox` }).click();
    await page.getByRole("menuitem", { name: `Stop ${input.email}'s sandbox now` }).click();
    const dialog = page.getByRole("dialog", { name: `Stop ${input.email}'s sandbox?` });
    await dialog.waitFor();
    const asked = await dialog.innerText();
    await page.screenshot({ path: join(input.out, "stop-dialog-1280.png") });
    await dialog.getByRole("button", { name: "Stop sandbox" }).click();
    const said = page.getByText(`Stopping ${input.email}'s sandbox.`);
    await said.waitFor({ timeout: 10000 });
    const text = await said.first().innerText();
    await context.close();
    console.log(JSON.stringify({ said: text, asked, problems, cut, reloaded }));
  } else if (input.step === "say") {
    // The person is on the task's page while it works: what they see comes live, not from its history.
    const { context, page } = await open(input.widths?.[0] ?? 1280, input.path);
    await page.getByRole("textbox", { name: "Message", exact: true }).fill(input.text);
    await page.keyboard.press("Enter");
    const missing = [];
    // What the task did stands folded under "Worked for …" once it has answered.
    await page.getByText(input.answer).filter({ visible: true }).first().waitFor({ timeout: input.seconds * 1000 });
    const before = await page.locator("main").innerText();
    await page.getByRole("button", { name: /Worked for/ }).last().click();
    for (const words of input.sees)
      await page.getByText(words).filter({ visible: true }).first().waitFor({ timeout: 10000 }).catch(() => missing.push(words));
    const texts = await page.locator("main").innerText();
    await page.screenshot({ path: join(input.out, `${input.name}.png`), fullPage: true });
    await context.close();
    console.log(JSON.stringify({ before, texts, missing, problems, cut, reloaded }));
  } else {
    throw new Error(`unknown step ${input.step}`);
  }
} finally {
  await browser.close();
}
