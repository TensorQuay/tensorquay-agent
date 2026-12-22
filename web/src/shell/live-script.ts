import { LANGUAGES } from "../i18n/generated/languages";
import en from "../i18n/locales/en.json";
import es from "../i18n/locales/es.json";
import fr from "../i18n/locales/fr.json";
import ja from "../i18n/locales/ja.json";
import ko from "../i18n/locales/ko.json";
import ms from "../i18n/locales/ms.json";
import ta from "../i18n/locales/ta.json";
import th from "../i18n/locales/th.json";
import vi from "../i18n/locales/vi.json";
import zhHans from "../i18n/locales/zh-Hans.json";

import { AWAITS_LIVE, NOT_LIVE_ID } from "./live-marks";

/** How long a control may wait for the page before the page says it didn't finish loading (WEB-U-643). */
export const LIVE_WAIT_MS = 10_000;

const CATALOGUES: Record<string, { messages: Record<string, string> }> = {
  en,
  es,
  fr,
  ja,
  ko,
  ms,
  ta,
  th,
  vi,
  "zh-Hans": zhHans,
};

/** Each language's three sentences, in the order negotiate() tries them; English where one is missing. */
const WORDS = Object.fromEntries(
  LANGUAGES.map(({ code }) => {
    const messages = CATALOGUES[code]?.messages ?? {};
    return [
      code,
      [
        messages["page.notLive"] ?? en.messages["page.notLive"],
        messages["page.notLiveReload"] ?? en.messages["page.notLiveReload"],
        messages["page.notLiveNewTab"] ?? en.messages["page.notLiveNewTab"],
      ],
    ];
  }),
);

/**
 * The layout's third inline script (with THEME_SCRIPT and SIDEBAR_SCRIPT, under the proxy's nonce). It runs whatever
 * chunk never arrived, which is when React can't say anything: after LIVE_WAIT_MS, if a control still carries the mark,
 * it shows a note in the person's language with a link that loads the same address again, and what to do if that
 * doesn't help. The language is the
 * remembered choice, else the browser's by negotiate()'s rule (translate.ts), else English: what I18nProvider picks after
 * hydration. Server-only: the words of all languages are in the page's HTML (made for each request, with its nonce),
 * never in a chunk.
 */
// copy-lint: not user copy (the script's own code; its words are the catalogues', in `words`)
export const LIVE_SCRIPT = `(function () {
  var words = ${JSON.stringify(WORDS).replace(/</g, "\\u003c")};
  function tags(tag) { var l = new Intl.Locale(tag).maximize(); return [l.language, l.script || ""]; }
  function chosen() {
    try { var kept = localStorage.getItem("tensorquay-language"); if (kept && Object.prototype.hasOwnProperty.call(words, kept)) return kept; } catch (e) {}
    var codes = Object.keys(words), wanted = navigator.languages || [];
    for (var i = 0; i < wanted.length; i++) {
      var w; try { w = tags(wanted[i]); } catch (e) { continue; }
      for (var j = 0; j < codes.length; j++) { var o = tags(codes[j]); if (o[0] === w[0] && o[1] === w[1]) return codes[j]; }
    }
    return "en";
  }
  setTimeout(function () {
    if (!document.querySelector("[${AWAITS_LIVE}]")) return;
    var note = document.getElementById("${NOT_LIVE_ID}");
    if (!note) { note = document.createElement("div"); note.id = "${NOT_LIVE_ID}"; note.setAttribute("role", "alert"); document.body.appendChild(note); }
    var code = chosen(), said = words[code], line = document.createElement("p"), link = document.createElement("a");
    // No space after a full-width mark (Japanese, Chinese); a space otherwise, which is also how Thai parts sentences.
    function gap(text) { return /[\u3002\uff01\uff1f]$/.test(text) ? "" : " "; }
    line.textContent = said[0] + gap(said[0]);
    // Without the fragment: a link to the same address and a fragment only scrolls; it doesn't load the page again.
    link.href = location.href.split("#")[0]; link.textContent = said[1];
    line.appendChild(link);
    // A file WebKit preloaded and lost stays lost on a reload of the same tab, though a new tab gets it.
    line.appendChild(document.createTextNode(gap(said[1]) + said[2]));
    note.textContent = ""; note.appendChild(line);
    note.className = "page-not-live"; note.setAttribute("lang", code); note.hidden = false;
  }, ${LIVE_WAIT_MS});
})();`;
