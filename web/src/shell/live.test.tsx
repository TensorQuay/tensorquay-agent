import { readFileSync } from "node:fs";
import { join } from "node:path";
import { runInNewContext } from "node:vm";

import { act, render } from "@testing-library/react";
import { renderToString } from "react-dom/server";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import Providers from "../app/providers";
import { LANGUAGES } from "../i18n/generated/languages";
import { negotiate } from "../i18n/translate";

import { AWAITS_LIVE, NOT_LIVE_ID, usePageLive } from "./live";
import { LIVE_SCRIPT, LIVE_WAIT_MS } from "./live-script";

const CODES = LANGUAGES.map((entry) => entry.code as string);
const LOCALES = join(__dirname, "../i18n/locales");

function words(code: string): {
  notLive: string;
  reload: string;
  newTab: string;
} {
  const { messages } = JSON.parse(
    readFileSync(join(LOCALES, `${code}.json`), "utf8"),
  ) as { messages: Record<string, string> };
  return {
    notLive: messages["page.notLive"] ?? "",
    reload: messages["page.notLiveReload"] ?? "",
    newTab: messages["page.notLiveNewTab"] ?? "",
  };
}

/** The server's HTML as the layout and a gated control give it: an empty note, and a control not yet live. */
function deadPage({ awaiting = true } = {}) {
  document.body.innerHTML = `<div id="${NOT_LIVE_ID}" role="alert" hidden></div><form method="post"><button type="submit" disabled ${awaiting ? `${AWAITS_LIVE}=""` : ""}>Sign in</button></form>`;
}

function note() {
  return document.getElementById(NOT_LIVE_ID) as HTMLElement;
}

/** Runs the layout's inline script the way the browser does before any chunk: only the page's own globals. */
function runScript(languages: readonly string[] = ["en-US"]) {
  runInNewContext(LIVE_SCRIPT, {
    document,
    localStorage,
    location: window.location,
    navigator: { languages },
    setTimeout,
    Intl,
  });
}

// WEB-U-643 (18.6.0): one script file that never arrived left the sign-in and setup pages with their button greyed and
// no word, in Chromium and WebKit. React can't say so when it never runs: the layout's inline script does, after a time.
describe("WEB-U-643 a page that never goes live says so", () => {
  beforeEach(() => {
    vi.useFakeTimers();
    localStorage.clear();
  });
  afterEach(() => {
    vi.useRealTimers();
    document.body.innerHTML = "";
  });

  it("waits 10 s, then says the page didn't finish loading and offers a reload of the same address", () => {
    expect(LIVE_WAIT_MS).toBe(10_000);
    deadPage();
    runScript();
    vi.advanceTimersByTime(LIVE_WAIT_MS - 1);
    expect(note().hidden).toBe(true);
    vi.advanceTimersByTime(1);
    expect(note().hidden).toBe(false);
    const english = words("en");
    expect(note().textContent).toContain(english.notLive);
    const link = note().querySelector("a");
    expect(link?.textContent).toBe(english.reload);
    expect(link?.getAttribute("href")).toBe(window.location.href);
    // A file WebKit preloaded and lost stays lost on a reload of the same tab; a new tab gets it.
    expect(note().textContent).toContain(english.newTab);
    expect(note().textContent?.indexOf(english.newTab)).toBeGreaterThan(
      note().textContent?.indexOf(english.reload) ?? Infinity,
    );
    expect(note().getAttribute("lang")).toBe("en");
  });

  it("links to the address without its fragment, which would only scroll", () => {
    window.history.replaceState(null, "", "/login#x");
    try {
      deadPage();
      runScript();
      vi.advanceTimersByTime(LIVE_WAIT_MS);
      const href = note().querySelector("a")?.getAttribute("href") ?? "";
      expect(href).not.toContain("#");
      expect(href).not.toBe(window.location.href);
      expect(href).toBe(`${window.location.origin}/login`);
    } finally {
      window.history.replaceState(null, "", "/");
    }
  });

  it("says nothing when no control is left waiting", () => {
    deadPage({ awaiting: false });
    runScript();
    vi.advanceTimersByTime(LIVE_WAIT_MS * 3);
    expect(note().hidden).toBe(true);
    expect(note().textContent).toBe("");
  });

  it("reads as three sentences in every language, each ending as that language ends one", () => {
    // The link is a sentence of its own: without its full stop, English read "Reload the page If it still doesn't load".
    deadPage();
    runScript();
    vi.advanceTimersByTime(LIVE_WAIT_MS);
    expect(note().textContent).toBe(
      "This page didn't finish loading. Reload the page. If it still doesn't load, close this tab and open the address again.",
    );
    for (const code of CODES) {
      const { notLive, reload, newTab } = words(code);
      // The mark the language ends its first sentence with ("." or "。"; none in Thai), and every piece ends so.
      const end = /[.。]$/.exec(notLive)?.[0] ?? "";
      for (const piece of [reload, newTab])
        if (end) expect(piece.endsWith(end), `${code}: ${piece}`).toBe(true);
        else expect(/[.。]$/.test(piece), `${code}: ${piece}`).toBe(false);
    }
  });

  it("puts no space after a full-width mark, and a space otherwise (Thai's own way between sentences)", () => {
    for (const [code, gap] of [
      ["ja", ""],
      ["zh-Hans", ""],
      ["th", " "],
      ["fr", " "],
    ] as const) {
      localStorage.setItem("tensorquay-language", code);
      deadPage();
      runScript();
      vi.advanceTimersByTime(LIVE_WAIT_MS);
      const { notLive, reload, newTab } = words(code);
      expect(note().textContent, code).toBe(
        [notLive, reload, newTab].join(gap),
      );
    }
  });

  it("speaks the remembered language before the browser's", () => {
    localStorage.setItem("tensorquay-language", "fr");
    deadPage();
    runScript(["ja-JP"]);
    vi.advanceTimersByTime(LIVE_WAIT_MS);
    expect(note().getAttribute("lang")).toBe("fr");
    expect(note().textContent).toContain(words("fr").notLive);
    expect(note().querySelector("a")?.textContent).toBe(words("fr").reload);
    expect(note().textContent).toContain(words("fr").newTab);
  });

  it("takes a remembered value that is no language for none", () => {
    localStorage.setItem("tensorquay-language", "constructor");
    deadPage();
    runScript(["ko-KR"]);
    vi.advanceTimersByTime(LIVE_WAIT_MS);
    expect(note().getAttribute("lang")).toBe("ko");
    expect(note().textContent).toContain(words("ko").notLive);
  });

  it.each([
    [["ja-JP"]],
    [["fr-CA"]],
    [["zh-CN"]],
    [["zh-TW", "ko"]],
    [["de-DE", "es"]],
    [["pt-BR"]],
    [["ms-MY"]],
    [["en-GB"]],
    [["not a tag", "th"]],
    [[]],
  ])("chooses as the app does after hydration for %j", (languages) => {
    deadPage();
    runScript(languages);
    vi.advanceTimersByTime(LIVE_WAIT_MS);
    const code = negotiate(languages, CODES);
    expect(note().getAttribute("lang")).toBe(code);
    expect(note().textContent).toContain(words(code).notLive);
  });

  it("the root carries a hidden mark until it is live, so any page that never goes live is covered", () => {
    const html = renderToString(
      <Providers>
        <p>A page with no control of its own</p>
      </Providers>,
    );
    expect(html).toMatch(
      new RegExp(`<span hidden="" ${AWAITS_LIVE}=""></span>`),
    );
    act(() => {
      render(
        <Providers>
          <p>A page with no control of its own</p>
        </Providers>,
      );
    });
    expect(document.querySelector(`[${AWAITS_LIVE}]`)).toBeNull();
  });

  it("takes the note away when the page goes live after it showed", () => {
    deadPage();
    runScript();
    vi.advanceTimersByTime(LIVE_WAIT_MS);
    expect(note().hidden).toBe(false);
    document.body.querySelector("form")?.remove();
    function Gated() {
      const { ready, mark } = usePageLive();
      return (
        <button type="submit" disabled={!ready} {...mark}>
          Sign in
        </button>
      );
    }
    act(() => {
      render(<Gated />);
    });
    expect(document.querySelector(`[${AWAITS_LIVE}]`)).toBeNull();
    expect(note().hidden).toBe(true);
  });
});
