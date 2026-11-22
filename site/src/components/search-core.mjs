// Search over the site's index, shared by the search box, the results page and the probe script
// (scripts/search-probe.mjs). Plain JavaScript, so the probe runs it under Node as the browser does.
import MiniSearch from "minisearch";

/** How much a section's kind weighs: the guides first, an API operation and the changelog next, a schema last. */
const KIND_WEIGHT = { guide: 1, api: 0.6, release: 0.5, schema: 0.25 };

/**
 * A word as the index keeps it: lower case, with a light English stemming so that "upgrade", "upgrades" and
 * "upgrading" meet, as do "stop" and "stopped", "share" and "shared".
 */
export function stem(word) {
  let term = word.toLowerCase();
  for (const suffix of ["ing", "ed", "es", "s", "e"]) {
    if (term.length - suffix.length >= 3 && term.endsWith(suffix) && !term.endsWith("ss")) {
      term = term.slice(0, -suffix.length);
      break;
    }
  }
  // "stopp" (from "stopped") is "stop"
  return /([b-df-hj-np-tv-z])\1$/.test(term) && term.length > 3 ? term.slice(0, -1) : term;
}

export function createIndex(sections) {
  const index = new MiniSearch({
    processTerm: (term) => stem(term),
    fields: ["heading", "page", "path", "text", "extra"],
    storeFields: ["url", "kind", "page", "heading", "path", "crumb", "text"],
    searchOptions: {
      boost: { heading: 4, page: 2, path: 1.5, text: 1, extra: 0.3 },
      prefix: (term) => term.length >= 3,
      fuzzy: (term) => (term.length >= 6 ? 0.15 : 0),
      combineWith: "AND",
      boostDocument: (_id, _term, stored) => KIND_WEIGHT[stored?.kind] ?? 1,
    },
  });
  index.addAll(sections);
  return index;
}

function normalise(value) {
  return value.toLowerCase().replace(/[^a-z0-9]+/g, " ").trim();
}

/**
 * The hits for a query, best first. Near-identical hits are folded into the first of them: two hits with the same
 * heading and the same opening words, or more than `perPage` hits from one page (the rest are counted in `more`).
 */
export function find(index, query, { limit = 8, perPage = 2 } = {}) {
  const words = query.trim();
  if (!words) return [];
  let results = index.search(words);
  // When every word must match and nothing does, any word may.
  if (!results.length) results = index.search(words, { combineWith: "OR" });
  const hits = [];
  const seen = new Map();
  const byPage = new Map();
  for (const result of results) {
    const key = `${normalise(result.heading || result.page)}|${normalise(result.text).slice(0, 60)}`;
    if (seen.has(key)) {
      seen.get(key).more += 1;
      continue;
    }
    const pageKey = result.url.split("#")[0];
    const onPage = byPage.get(pageKey);
    if (onPage && onPage.count >= perPage) {
      onPage.last.more += 1;
      continue;
    }
    const hit = { ...result, more: 0 };
    seen.set(key, hit);
    byPage.set(pageKey, { count: (onPage?.count ?? 0) + 1, last: hit });
    hits.push(hit);
    if (hits.length >= limit) break;
  }
  return hits;
}

/** The sentence of a section that best shows why it matched: the first one with a query word, cut at a word. */
export function sentence(text, query, max = 200) {
  if (!text) return "";
  const words = normalise(query)
    .split(" ")
    .filter((word) => word.length > 1);
  // A sentence ends at . ! or ? followed by a space and a capital, so "gateway.toml" and "e.g. this" stay whole.
  const sentences = text.split(/(?<=[.!?])\s+(?=[A-Z"“(`])/);
  const found =
    sentences.find((part) => words.every((word) => normalise(part).includes(word))) ??
    sentences.find((part) => words.some((word) => normalise(part).includes(word))) ??
    sentences[0];
  const trimmed = found.trim();
  if (trimmed.length <= max) return trimmed;
  const cut = trimmed.slice(0, max);
  return `${cut.slice(0, cut.lastIndexOf(" "))}…`;
}
