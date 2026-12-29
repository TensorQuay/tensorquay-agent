import { readFileSync } from "node:fs";
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";

import { expect, test, type Locator, type Page } from "@playwright/test";

import { axe } from "./settings-page";
import { afterStart, budget } from "./stack-start";

// WEB-E2E-037 and SEC-059 on the real stack (ADR-0039 §5, §6 and §9), and slice 3's record on the page: the browser
// half of crates/tqa-sandbox/tests/egress/desktop_live.py, which owns the stack, a real Desktop sandbox, the scripted
// model's runs and every check of what reached the desktop. Each phase is one test the driver runs in turn.
test.skip(
  process.env.TQA_STACK_SUITE !== "screen",
  "Requires the owned desktop stack",
);

// Read, not imported (Playwright loads specs as ES modules), as e2e/screen.spec.ts does: the panel's words are the
// merged wording, so a reworded line can't leave this spec waiting on copy the page no longer shows.
const en = JSON.parse(readFileSync("src/i18n/locales/en.json", "utf8")) as {
  messages: Record<string, string>;
};
const words = (key: string) => {
  const found = en.messages[key];
  if (found === undefined) throw new Error(`en.json has no ${key}`);
  return found;
};

const PHASE = process.env.TQA_SCREEN_PHASE;
const TASK = process.env.TQA_SCREEN_TASK ?? "";

async function signIn(page: Page) {
  await page.goto("/login");
  await page
    .getByLabel("Email", { exact: true })
    .fill(process.env.TQA_SCREEN_EMAIL ?? "");
  await page
    .getByLabel("Password", { exact: true })
    .fill(process.env.TQA_STACK_PASSWORD ?? "");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page.getByLabel("Message", { exact: true })).toBeFocused();
}

/** Opens every finished run's steps, which fold under "Worked for". */
async function openSteps(page: Page) {
  const worked = page.getByRole("button", { name: /^Worked for/ });
  for (const each of await worked.all())
    if ((await each.getAttribute("aria-expanded")) === "false")
      await each.click();
}

/** Opens the click on Save among the run's steps, bounded on its own with the reason: a run that never reached the
 * form has no such step, and the click alone waited out the test's whole budget with nothing said (c16's sign-in
 * rerun, 12 Oct 2026). */
async function openSaved(page: Page) {
  const saved = page.getByRole("button", { name: /^Clicked “Save”/ });
  // Each try opens any run's steps still folded: under load a run's group can arrive after the first openSteps, and
  // stay folded with the step inside it (the 16d integration, 12 Oct 2026).
  await expect(async () => {
    await openSteps(page);
    await expect(saved).toBeVisible({ timeout: 2_000 });
  }, "the run's click on Save is among its steps (did the run reach the form?)").toPass(
    { timeout: 30_000 },
  );
  await saved.click();
}

/** Expects `line` among the run's steps, opening any still folded on each try, as {@link openSaved} does: under load a
 * run's group can render after one openSteps and stay folded with the line inside it (the 16u integration's caps
 * check, 18 Oct 2026). */
async function inSteps(page: Page, line: Locator, what: string) {
  await expect(async () => {
    await openSteps(page);
    await expect(line).toBeVisible({ timeout: 2_000 });
  }, what).toPass({ timeout: afterStart(60_000) });
}

async function send(page: Page, text: string) {
  const input = page.getByLabel("Message", { exact: true });
  await input.fill(text);
  await input.press("Enter");
  // Done again: the status first leaves Done for the new run.
  await expect(page.getByLabel("Run status")).not.toHaveText("Done");
  await expect(page.getByLabel("Run status")).toHaveText("Done", {
    timeout: afterStart(90_000),
  });
}

/** A picture the gateway served, loaded in the room its size reserves. */
async function loaded(picture: Locator) {
  await expect(picture).toBeVisible();
  await expect
    .poll(() =>
      picture.evaluate((image: HTMLImageElement) => image.naturalWidth),
    )
    .toBeGreaterThan(0);
}

/** The Screen panel, opened from the task's bar when it isn't open already. */
async function screenPanel(page: Page) {
  const panel = page.getByRole("region", { name: "Screen" });
  if ((await panel.count()) === 0)
    await page.getByRole("button", { name: "Screen", exact: true }).click();
  await expect(panel).toBeVisible();
  return panel;
}

/** Take over, then sign in to the fixture site by hand in the desktop's browser, then Hand back. */
async function signInByHand(page: Page, panel: Locator) {
  await panel.getByRole("button", { name: "Take over" }).click();
  // Typed only under plain control: after a run the desktop's browser starts again, and the line says a sign-in may
  // not last until the runtime says it is up and focused (RT-I-055, GW-U-203; 16r's sec_059_a typed into a desktop
  // with no browser yet). The runtime waits up to 20 s for it, past the gateway's 10 s, so this waits longer.
  await expect(panel.getByRole("status").first()).toHaveText(
    words("screen.control"),
    { timeout: afterStart(45_000) },
  );
  // Under control the picture takes keys and pointer, so it is an application, not an image (screen.test.tsx).
  const picture = panel.getByRole("application", {
    name: words("screen.pictureControl"),
  });
  // The runtime's browser is open on the desktop, blank (ADR-0039 §6): focus the picture, then its address bar.
  await picture.click();
  // Chromium gives ctrl+L to the page first and focuses its address bar only once the page passes it on, so a letter
  // sent within that round trip lands in the page: typed at once, the URL lost its first letters and "ttp://…" asked
  // to open xdg-open (c16, 12 Oct 2026). A fixed pause wasn't always enough under load (500 ms: the sign-in "went
  // nowhere" on 24 and 27 Nov 2026). The test can't see the desktop's address bar, so it types the address twice, as a
  // person would retype it: Escape first closes the dialog a garbled try opens, and a second each time lets the bar
  // take focus. Opening the sign-in page again sets the same cookie, and the driver counts only that it was reached.
  for (let attempt = 0; attempt < 2; attempt += 1) {
    await page.keyboard.press("Escape");
    await page.keyboard.press("Control+l");
    await page.waitForTimeout(1_000);
    await page.keyboard.type(process.env.TQA_SCREEN_LOGIN ?? "", {
      delay: 20,
    });
    await page.keyboard.press("Enter");
    // The site's page loads and sets its cookie; the driver checks where it landed.
    await page.waitForTimeout(3_000);
  }
  await panel.getByRole("button", { name: "Hand back" }).click();
  await expect(panel.getByRole("status").first()).toHaveText(
    words("screen.handedBackIdle"),
  );
}

async function result(checked: string[]) {
  const file = process.env.TQA_STACK_RESULT;
  if (file) await writeFile(file, JSON.stringify({ checked }));
}

test("WEB-E2E-037 a real desktop run watched, its pictures and replay, then a Take over to sign in", async ({
  page,
}) => {
  test.skip(PHASE !== "watch", "The driver's first sign-in phase");
  test.setTimeout(budget(1, 600_000));
  const checked: string[] = [];
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("Open the form and save it");
  await input.press("Enter");
  // The first desktop action opens the Screen tab by itself (WEB-U-243), watching the real desktop.
  const panel = page.getByRole("region", { name: "Screen" });
  await expect(panel).toBeVisible({ timeout: afterStart(60_000) });
  await expect(
    panel.getByRole("img", { name: words("screen.picture") }),
  ).toBeVisible();
  await expect(panel.locator("canvas")).toBeVisible();
  checked.push("watching");
  await expect(page.getByLabel("Run status")).toHaveText("Done", {
    timeout: afterStart(120_000),
  });
  await axe(page);

  await openSteps(page);
  await openSaved(page);
  await loaded(page.getByRole("img", { name: "Before" }).first());
  await loaded(page.getByRole("img", { name: "After" }).first());
  checked.push("pictures");

  await panel.getByRole("button", { name: "Replay" }).click();
  const step = panel.getByText(/^Step \d+ of \d+ · /);
  await expect(step).toBeVisible();
  const last = await step.textContent();
  await panel.getByRole("button", { name: "Previous step" }).click();
  await expect(step).not.toHaveText(last ?? "");
  await panel.getByRole("button", { name: "Live" }).click();
  checked.push("replay");

  await expect(page.getByText(words("tool.computerStale"))).toBeVisible();
  checked.push("stale");

  await signInByHand(page, panel);
  checked.push("take-over");
  await expect(page.getByText(words("screen.noticeTakenOver"))).toBeVisible();
  await expect(
    page.getByText(words("screen.noticeHandedBack").replace(/\{time\}.*$/, "")),
  ).toBeVisible();
  await axe(page);
  checked.push("handed-back");

  // The run that follows the sign-in, then the one after it: the driver reads what the site said to each.
  await send(page, "Check who the site thinks you are");
  await send(page, "Check again");
  await result(checked);
});

test("SEC-059 a sign-in by hand with no run after it", async ({ page }) => {
  test.skip(PHASE !== "sign-in", "The driver's second sign-in phase");
  test.setTimeout(budget(0, 120_000));
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  await signInByHand(page, await screenPanel(page));
  await result(["signed-in"]);
});

/** Opens the panel's ⋯ menu and returns the kept sign-in's switch (WEB-U-475). */
async function keepSwitch(page: Page, panel: Locator) {
  await panel
    .getByRole("button", { name: "More actions for the screen" })
    .click();
  const item = page.getByRole("menuitemcheckbox", {
    name: new RegExp(`^${words("screen.keepSignIn")}`),
  });
  await expect(item).toBeVisible();
  return item;
}

/** The panel's line naming the ends of a kept sign-in, with the installation's own hours. */
const endsLine = (panel: Locator) =>
  panel.getByText(
    new RegExp(
      `^${words("screen.keepSignInEnds")
        .replace(/[.*+?^${}()|[\]\\]/g, "\\$&")
        .replace("\\{hours\\}", "\\d+")}$`,
    ),
  );

/** A screenshot of the page to the evidence folder, light and dark, when the driver gives one. */
async function capture(page: Page, name: string) {
  const directory = process.env.TQA_WEB_EVIDENCE_DIR;
  if (!directory) return;
  await mkdir(directory, { recursive: true });
  for (const colorScheme of ["light", "dark"] as const) {
    await page.emulateMedia({ colorScheme });
    await page.screenshot({
      path: join(directory, `stack-screen-${name}-${colorScheme}.png`),
    });
  }
  await page.emulateMedia({ colorScheme: "light" });
}

// WEB-E2E-125 (GW-I-324, RT-I-060, WEB-U-475 on the real stack): the driver's `kept` case turns the switch on or off
// here (TQA_SCREEN_KEPT_TO), and checks what the desktop's browser then keeps or loses by itself.
test("WEB-E2E-125 the kept sign-in's switch, turned on or off from the Screen panel", async ({
  page,
}) => {
  test.skip(PHASE !== "kept-switch", "The driver's kept case");
  test.setTimeout(budget(0, 120_000));
  const to = process.env.TQA_SCREEN_KEPT_TO;
  if (to !== "on" && to !== "off")
    throw new Error("The driver must say TQA_SCREEN_KEPT_TO=on|off");
  const checked: string[] = [];
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  const panel = await screenPanel(page);
  const item = await keepSwitch(page, panel);
  await expect(item).toHaveAttribute(
    "aria-checked",
    to === "on" ? "false" : "true",
  );
  checked.push(to === "on" ? "was-off" : "was-on");
  await item.click();
  await expect(await keepSwitch(page, panel)).toHaveAttribute(
    "aria-checked",
    to === "on" ? "true" : "false",
  );
  await page.keyboard.press("Escape");
  checked.push(to === "on" ? "turned-on" : "turned-off");
  if (to === "on") {
    await expect(endsLine(panel)).toBeVisible();
    checked.push("ends-line");
  } else {
    await expect(endsLine(panel)).toHaveCount(0);
    checked.push("no-ends-line");
  }
  // Said in the transcript, so the task's history keeps the change.
  await expect(
    page
      .getByRole("region", { name: "Transcript" })
      .getByText(
        words(
          to === "on"
            ? "screen.noticeSignInKept"
            : "screen.noticeSignInReleased",
        ),
      ),
  ).toBeVisible();
  checked.push("notice");
  await axe(page);
  await capture(page, `kept-${to}`);
  await result(checked);
});

// WEB-E2E-125 (RT-I-061 on the real stack): the driver killed the desktop's browser inside a run; that run's end reset
// started it again and said whether it is ready. A Take over now is granted plain only when it did: the not-ready line
// (GW-U-203) would say a sign-in may not last. Nothing is typed; the driver's next run proves the keys land.
test("WEB-E2E-125 a Take over after the browser died in a run finds it started again and ready", async ({
  page,
}) => {
  test.skip(PHASE !== "kept-ready", "The driver's kept case");
  test.setTimeout(budget(0, 120_000));
  const checked: string[] = [];
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  const panel = await screenPanel(page);
  await panel.getByRole("button", { name: "Take over" }).click();
  // The runtime waits up to 20 s for the started-again browser's window, past the gateway's 10 s: a grant made before
  // the reset is settled once it comes (GW-U-203), so the line is waited for, as signInByHand waits.
  await expect(panel.getByRole("status").first()).toHaveText(
    words("screen.control"),
    { timeout: afterStart(45_000) },
  );
  checked.push("control-ready");
  await capture(page, "kept-ready");
  await panel.getByRole("button", { name: "Hand back" }).click();
  await expect(panel.getByRole("status").first()).toHaveText(
    words("screen.handedBackIdle"),
  );
  checked.push("handed-back");
  await result(checked);
});

// WEB-E2E-125: after Clear the browser's sign-ins the switch is as it was (TQA_SCREEN_KEPT_IS), and the panel still
// names the ends when it is on.
test("WEB-E2E-125 the kept sign-in's switch, read without changing it", async ({
  page,
}) => {
  test.skip(PHASE !== "kept-state", "The driver's kept case");
  test.setTimeout(budget(0, 120_000));
  const is = process.env.TQA_SCREEN_KEPT_IS;
  if (is !== "on" && is !== "off")
    throw new Error("The driver must say TQA_SCREEN_KEPT_IS=on|off");
  const checked: string[] = [];
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  const panel = await screenPanel(page);
  await expect(await keepSwitch(page, panel)).toHaveAttribute(
    "aria-checked",
    is === "on" ? "true" : "false",
  );
  await page.keyboard.press("Escape");
  checked.push(`is-${is}`);
  if (is === "on") {
    await expect(endsLine(panel)).toBeVisible();
    checked.push("ends-line");
  }
  await capture(page, `kept-state-${is}`);
  await result(checked);
});

test("SEC-059 Sign out everywhere from the Screen panel", async ({ page }) => {
  test.skip(PHASE !== "sign-out", "The driver's last sign-in phase");
  test.setTimeout(budget(0, 120_000));
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  const panel = await screenPanel(page);
  await panel
    .getByRole("button", { name: "More actions for the screen" })
    .click();
  await page
    .getByRole("menuitem", { name: words("screen.signOutEverywhere") })
    .click();
  const dialog = page.getByRole("dialog", {
    name: words("screen.signOutTitle"),
  });
  await dialog.getByRole("button", { name: words("screen.signOut") }).click();
  // Said under the panel and kept in the transcript: the panel's own line.
  await expect(panel.getByText(words("screen.signedOut"))).toBeVisible();
  await axe(page);
  await result(["signed-out"]);
});

test("Slice 3's record on the page: evidence, refusals and a full task stopped", async ({
  page,
}) => {
  test.skip(PHASE !== "record", "The driver's record phase");
  test.setTimeout(budget(0, 180_000));
  const checked: string[] = [];
  await page.setViewportSize({ width: 1440, height: 900 });
  await signIn(page);

  await page.goto(`/c/${TASK}`);
  await expect(page.getByLabel("Run status")).toHaveText("Done");
  await openSteps(page);
  await openSaved(page);
  await loaded(page.getByRole("img", { name: "Before" }).first());
  await loaded(page.getByRole("img", { name: "After" }).first());
  checked.push("acted");
  await expect(
    page.getByText(words("tool.computerStale")).first(),
  ).toBeVisible();
  checked.push("stale");
  await expect(
    page.getByText(words("tool.computerScreenshotTooLarge")),
  ).toBeVisible();
  await axe(page);
  checked.push("too-detailed");

  await page.goto(`/c/${process.env.TQA_SCREEN_CAPPED ?? ""}`);
  await expect(page.getByLabel("Run status")).toHaveText("Done");
  await inSteps(
    page,
    page.getByText(words("tool.computerScreenshotLimit")),
    "the run's screenshot limit is among its steps",
  );
  await inSteps(
    page,
    page.getByText(words("tool.computerActionLimit")),
    "the run's action limit is among its steps",
  );
  checked.push("caps");

  // The full task: the gateway stopped its run at its state bound before any picture (GW-I-091), so the page says
  // Stopped and shows none.
  await page.goto(`/c/${process.env.TQA_SCREEN_FULL ?? ""}`);
  await expect(page.getByLabel("Run status")).toHaveText(words("run.stopped"));
  await expect(
    page.getByRole("img", { name: words("screen.after") }),
  ).toHaveCount(0);
  await expect(
    page.getByRole("img", { name: words("screen.before") }),
  ).toHaveCount(0);
  await axe(page);
  checked.push("state-full");
  await result(checked);
});

/**
 * Asks the driver (desktop_bridge.py) for `word` through the cue file, and waits for its answer: `typed` with the form's
 * field once the keys have reached it, `cut` once the desktop's bridge is cut, `read` with the field as the desktop's
 * browser holds it.
 */
async function cue(word: string): Promise<string> {
  const file = process.env.TQA_SCREEN_CUE;
  if (!file) throw new Error("The driver must give TQA_SCREEN_CUE");
  await writeFile(file, word);
  let answer = "";
  await expect
    .poll(
      async () => {
        answer = await readFile(`${file}.done`, "utf8").catch(() => "");
        return answer.startsWith(`${word}\n`);
      },
      { message: `the driver's answer to ${word}`, timeout: 120_000 },
    )
    .toBe(true);
  return answer.slice(word.length + 1);
}

/**
 * Puts the keyboard in the form the run left open: its Name field is the page's first, so a click on the page, then
 * Tab, with a person's pause between the two. The desktop's browser may take a click a tenth of a second after it was
 * made, and the keys behind it at once. A Tab pressed right after the click then puts the cursor in the field, a letter
 * goes in, and the late click takes the focus away again (27 Dec 2026: "b" of "before").
 */
async function intoTheForm(page: Page, picture: Locator) {
  await picture.click();
  await page.waitForTimeout(1_000);
  await page.keyboard.press("Tab");
}

// WEB-E2E-204 (GW-I-502 on the real stack; ADR-0039 §6, amended 19 Dec 2026): the driver's `bridge` case. The person
// holds the screen and types in the fixture form's field; the driver cuts the desktop's bridge from inside the
// sandbox, which keeps running. During the wait the picture stays as last seen, the panel says it reconnects and that
// the person keeps control, Hand back stays offered, keys typed are dropped, and a message waits. Back within the wait
// (TQA_SCREEN_AWAY "back"): the picture moves, control is still the person's, no line in the transcript, and the field
// holds only what was typed before the cut. Kept away past 60 s ("gone"): the transcript's line says the screen stopped
// answering, the panel offers Take over once the screen is back, and the waiting message's run starts.
test("WEB-E2E-204 a Take over kept through a desktop screen that stops answering", async ({
  page,
}) => {
  test.skip(PHASE !== "bridge", "The driver's bridge case");
  test.setTimeout(budget(0, 420_000));
  const checked: string[] = [];
  const width = Number(process.env.TQA_SCREEN_WIDTH ?? "1280");
  const away = process.env.TQA_SCREEN_AWAY ?? "back";
  await page.setViewportSize({ width, height: width === 390 ? 844 : 900 });
  await signIn(page);
  await page.goto(`/c/${TASK}`);
  const panel = await screenPanel(page);
  const status = panel.getByRole("status").first();
  await panel.getByRole("button", { name: "Take over" }).click();
  await expect(status).toHaveText(words("screen.control"), {
    timeout: afterStart(45_000),
  });
  const picture = panel.getByRole("application", {
    name: words("screen.pictureControl"),
  });
  // The desktop is there once its first frame is drawn, a moment after control: nobody types into an empty picture.
  await expect
    .poll(
      () =>
        picture
          .locator("canvas")
          .last()
          .evaluate((shown) => {
            const canvas = shown as HTMLCanvasElement;
            const middle = canvas.width
              ? canvas
                  .getContext("2d")
                  ?.getImageData(canvas.width >> 1, canvas.height >> 1, 1, 1)
              : undefined;
            return middle?.data[3] ?? 0;
          }),
      { message: "the desktop's first frame", timeout: 30_000 },
    )
    .toBe(255);
  await intoTheForm(page, picture);
  await page.keyboard.type("before", { delay: 30 });
  expect(await cue("typed"), "typed before the cut").toBe("before");
  checked.push("control");

  await cue("cut");
  checked.push("cut");
  await expect(status).toHaveText(words("screen.controlScreenAway"), {
    timeout: 20_000,
  });
  // The picture stays as last seen, control is still the person's: Hand back offered, no Take over.
  await expect(picture.locator("canvas").last()).toBeVisible();
  await expect(panel.getByRole("button", { name: "Hand back" })).toBeVisible();
  await expect(panel.getByRole("button", { name: "Take over" })).toHaveCount(0);
  await expect(status).toBeInViewport({ ratio: 1 });
  expect(
    await page.evaluate(
      () => document.documentElement.scrollWidth <= window.innerWidth,
    ),
  ).toBe(true);
  await capture(page, `bridge-away-${width}`);
  checked.push("reconnecting");
  // Typed during the wait: dropped, never sent later.
  await picture.click();
  await page.keyboard.type("during", { delay: 30 });
  // A message waits: no run starts while the screen is taken over.
  const input = page.getByLabel("Message", { exact: true });
  await input.fill("Do the form steps again.");
  await input.press("Enter");
  await expect(
    page.getByText("Do the form steps again.").first(),
  ).toBeVisible();
  await page.waitForTimeout(2_000);
  await expect(page.getByLabel("Run status")).not.toHaveText(/^Working/);
  checked.push("message-waits");

  if (away === "back") {
    await expect(status).toHaveText(words("screen.control"), {
      timeout: 60_000,
    });
    await expect(panel.getByRole("button", { name: "Take over" })).toHaveCount(
      0,
    );
    checked.push("back");
    expect(await cue("read"), "only what was typed before the cut").toBe(
      "before",
    );
    checked.push("field-kept");
    // The desktop takes the person's keys again, and its picture moves with them, on the connection that came back.
    const canvas = picture.locator("canvas").last();
    const seen = () =>
      canvas.evaluate((shown) => (shown as HTMLCanvasElement).toDataURL());
    const before = await seen();
    await canvas.focus();
    await page.keyboard.type(" and after", { delay: 30 });
    await expect.poll(seen, { timeout: 15_000 }).not.toBe(before);
    expect(await cue("read-again")).toBe("before and after");
    checked.push("types-again");
    await expect(
      page.getByText(/ended the Take over|handed back when/),
    ).toHaveCount(0);
    checked.push("no-line");
    await capture(page, `bridge-back-${width}`);
    // The waiting message's run starts at the hand-back, so the panel doesn't ask for a message; an earlier phase has its line too.
    const lines = page.getByText(
      /^You handed back the desktop after \d+ (s|min)\.$/,
    );
    const earlier = await lines.count();
    await panel.getByRole("button", { name: "Hand back" }).click();
    await expect(lines).toHaveCount(earlier + 1);
    await expect(status).toHaveText(words("screen.watchingIdle"));
    checked.push("handed-back");
  } else {
    await expect(
      page.getByText(
        /^The desktop's screen stopped answering, which ended the Take over after \d+ (s|min)\.$/,
      ),
    ).toBeVisible({ timeout: 90_000 });
    checked.push("bridge-lost-line");
    await expect(panel.getByRole("button", { name: "Take over" })).toBeVisible({
      timeout: afterStart(120_000),
    });
    await capture(page, `bridge-lost-${width}`);
    checked.push("take-over-again");
  }
  await result(checked);
});

// WEB-E2E-267 (GW-I-607 and GW-I-608 on the real stack; ADR-0039 §6, amended 25 Dec 2026): the driver's `held` case. A
// sign-in lasts 120 s on this stack. The person holds the desktop and types past that end, with the browser's own cookie:
// a browser drops a cookie by its own clock, whatever the gateway has stored, so only this case sees that half.
test("WEB-E2E-267 a desktop held longer than a sign-in lasts", async ({
  page,
  context,
}) => {
  test.skip(PHASE !== "held", "The driver's held case");
  test.setTimeout(budget(0, 480_000));
  const checked: string[] = [];
  const refused: string[] = [];
  page.on("response", (answer) => {
    if (answer.status() === 401) refused.push(new URL(answer.url()).pathname);
  });
  await signIn(page);
  const signedIn = Date.now();
  await page.goto(`/c/${TASK}`);
  const panel = await screenPanel(page);
  const status = panel.getByRole("status").first();
  const input = page.getByLabel("Message", { exact: true });
  const takeOver = async () => {
    await panel.getByRole("button", { name: "Take over" }).click();
    await expect(status).toHaveText(words("screen.control"), {
      timeout: afterStart(45_000),
    });
  };
  await takeOver();
  await input.fill("Do the form steps again.");
  await input.press("Enter");
  await expect(
    page.getByText("Do the form steps again.").first(),
  ).toBeVisible();
  await intoTheForm(
    page,
    panel.getByRole("application", { name: words("screen.pictureControl") }),
  );
  await page.keyboard.type("before", { delay: 30 });
  expect(await cue("typed")).toBe("before");
  checked.push("control");

  // Typing on, a letter every five seconds, until well past the end and past the page's next regular read (30 s).
  let typed = "before";
  while (Date.now() - signedIn < 200_000) {
    await page.keyboard.type("x");
    typed += "x";
    await expect(status).toHaveText(words("screen.control"));
    await page.waitForTimeout(5_000);
  }
  expect(refused, "requests answered 401 while holding").toEqual([]);
  expect(new URL(page.url()).pathname).toBe(`/c/${TASK}`);
  expect(await cue("read"), "every letter reached the desktop").toBe(typed);
  await expect(page.getByLabel("Run status")).not.toHaveText(/^Working/);
  checked.push("held-past-the-end");
  await capture(page, "held-past-the-end");

  await panel.getByRole("button", { name: "Hand back" }).click();
  await expect(page.getByLabel("Run status")).not.toHaveText("Done");
  await expect(page.getByLabel("Run status")).toHaveText("Done", {
    timeout: afterStart(90_000),
  });
  checked.push("message-went-after");

  // Held once more, and signed out in another tab of the same browser.
  await takeOver();
  await input.fill("Two lines\nnot sent yet");
  const other = await context.newPage();
  await other.goto("/");
  await other
    .getByRole("button", { name: words("account.label"), exact: true })
    .click();
  await other.getByRole("menuitem", { name: words("account.signOut") }).click();
  await expect(other).toHaveURL(/\/login/);
  await expect(status).toHaveText(words("screen.signInEnded"), {
    timeout: 30_000,
  });
  // Past the page's next regular read, it still stands there.
  await page.waitForTimeout(35_000);
  expect(new URL(page.url()).pathname).toBe(`/c/${TASK}`);
  await capture(page, "held-signed-out");
  checked.push("says-why");
  await panel
    .getByRole("button", { name: words("screen.signInAgain") })
    .click();
  await expect(page).toHaveURL(/\/login\?next=/);
  await page
    .getByLabel("Email", { exact: true })
    .fill(process.env.TQA_SCREEN_EMAIL ?? "");
  await page
    .getByLabel("Password", { exact: true })
    .fill(process.env.TQA_STACK_PASSWORD ?? "");
  await page.getByRole("button", { name: "Sign in", exact: true }).click();
  await expect(page).toHaveURL(new RegExp(`/c/${TASK}`));
  await expect(input).toHaveValue("Two lines\nnot sent yet");
  checked.push("back-with-the-text");
  await result(checked);
});
