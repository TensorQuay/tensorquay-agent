import { expect, test, type Page } from "@playwright/test";

import { capture } from "./evidence";

// WEB-U-643 in a real browser: one script file of /login that never arrives leaves Sign in waiting, and the layout's
// inline script says so after 10 s with a link that loads the address again. The file cut is the one /login both
// preloads and loads as a script (its name changes with every build, so it is read from the page's own HTML).

export const NOTE = "#page-not-live";
export const SAID = "This page didn't finish loading.";
export const RELOAD = "Reload the page.";
export const NEW_TAB =
  "If it still doesn't load, close this tab and open the address again.";

/** The chunk /login names twice: as `<link rel="preload" as="script">` and as `<script src>`. */
export async function preloadedScript(page: Page): Promise<string> {
  const html = await (await page.request.get("/login")).text();
  const preloads = [
    ...html.matchAll(/<link rel="preload" as="script"[^>]*href="([^"]+)"/g),
  ].map((match) => match[1]);
  const scripts = new Set(
    [...html.matchAll(/<script src="([^"]+)"/g)].map((match) => match[1]),
  );
  const both = preloads.filter((path) => path && scripts.has(path));
  expect(both, "a chunk /login both preloads and runs").not.toEqual([]);
  return both[0] as string;
}

/** Cuts the first request for `file`, as a connection that drops would; later requests go through. */
export async function cutOnce(page: Page, file: string) {
  let cut = false;
  await page.route(
    (url) => url.pathname === file,
    async (route) => {
      if (cut) return route.continue();
      cut = true;
      await route.abort("connectionreset");
    },
  );
}

export const signIn = (page: Page) =>
  page.getByRole("button", { name: "Sign in", exact: true });

type Engine = "chromium" | "webkit";

/** The page runs in the engine the case names (the project is named chromium whatever the engine). */
export function inEngine(page: Page, browserName: Engine) {
  expect(page.context().browser()?.browserType().name()).toBe(browserName);
}

/**
 * No note while the page's own clock (performance.now(), from its navigation; the script's timer starts later, as the
 * page parses) is under `bound` ms. A run that reaches the page only after that can't judge "not before", and says so.
 */
async function noNoteBefore(page: Page, bound: number) {
  const id = NOTE.slice(1);
  const read = () =>
    page.evaluate((note) => {
      const element = document.getElementById(note);
      return {
        now: performance.now(),
        shown: Boolean(element && !element.hidden),
      };
    }, id);
  let { now, shown } = await read();
  expect(
    now,
    `the run was too slow to judge: the page was already ${Math.round(now)} ms old`,
  ).toBeLessThan(bound);
  while (now < bound) {
    expect(shown, `the note at ${Math.round(now)} ms of the page's clock`).toBe(
      false,
    );
    await page.waitForTimeout(250);
    ({ now, shown } = await read());
  }
}

/** A cut chunk: no note before 9.5 s of the page's clock, then the note within 13 s, its words and link, then the way back that engine has. */
export async function noteThenWayBack(page: Page, browserName: Engine) {
  const file = await preloadedScript(page);
  await cutOnce(page, file);
  await page.goto("/login");
  await expect(signIn(page)).toBeDisabled();
  await noNoteBefore(page, 9_500);
  await expect(page.getByRole("alert").filter({ hasText: SAID })).toBeVisible({
    timeout: 5_000,
  });
  const note = page.locator(NOTE);
  await expect(note).toContainText(NEW_TAB);
  const link = note.getByRole("link", { name: RELOAD });
  await expect(link).toHaveAttribute("href", /\/login$/);
  await expect(signIn(page)).toBeDisabled();
  await capture(page, `page-not-live-note-${browserName}`);

  if (browserName === "chromium") {
    // Chromium asks for the lost file again on a reload of the same tab.
    await link.click();
    await expect(signIn(page)).toBeEnabled({ timeout: 10_000 });
  } else {
    // WebKit keeps a preload it lost for the tab (measured 17 Dec): the note's last sentence. A new page gets it.
    const fresh = await page.context().newPage();
    await fresh.goto("/login");
    await expect(signIn(fresh)).toBeEnabled({ timeout: 10_000 });
    await expect(fresh.locator(NOTE)).toBeHidden();
    await fresh.close();
  }
}

/** Uncut: the page goes live and, 11 s later, there is still no note. */
export async function liveWithoutNote(page: Page, browserName: Engine) {
  await page.goto("/login");
  await expect(signIn(page)).toBeEnabled({ timeout: 10_000 });
  await page.waitForTimeout(11_000);
  await expect(page.locator(NOTE)).toBeHidden();
  await expect(page.getByText(SAID)).toHaveCount(0);
  await capture(page, `page-not-live-live-${browserName}`);
}

/**
 * Opens a form of a page nobody is signed in to, for the suites' own sign-in. One lost script file leaves its button off (Docker
 * changes the machine's networks beside the browser: ERR_NETWORK_CHANGED), and after 10 s the page offers to load it again:
 * they take that link, as a person would, once, and the report says so. A page that is lost again fails there.
 */
export async function opensLive(page: Page, path: string) {
  await page.goto(path);
  const live = page.locator('button[type="submit"]:enabled').first();
  const again = page.locator(NOTE).getByRole("link", { name: RELOAD });
  await expect(live.or(again).first()).toBeVisible({ timeout: 30_000 });
  if (!(await again.isVisible())) return;
  test.info().annotations.push({
    type: "a script file was lost",
    description: `${path} was loaded again by its own link (WEB-U-643)`,
  });
  await again.click();
  await expect(live).toBeVisible({ timeout: 30_000 });
}
