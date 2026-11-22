// Loads the site's search index once and searches it in the browser.
import MiniSearch, { type SearchResult } from "minisearch";

export type Section = { id: number; url: string; page: string; heading: string; crumb: string; text: string };
export type Hit = Section & { score: number };

let loading: Promise<MiniSearch<Section>> | null = null;

export function loadIndex(baseUrl: string): Promise<MiniSearch<Section>> {
  loading ??= fetch(`${baseUrl}search-index.json`)
    .then((answer) => {
      if (!answer.ok) throw new Error(`search index: ${answer.status}`);
      return answer.json() as Promise<Section[]>;
    })
    .then((sections) => {
      const index = new MiniSearch<Section>({
        fields: ["page", "heading", "text"],
        storeFields: ["url", "page", "heading", "crumb", "text"],
        searchOptions: { boost: { heading: 3, page: 2 }, prefix: true, fuzzy: 0.15, combineWith: "AND" },
      });
      index.addAll(sections);
      return index;
    })
    .catch((error: unknown) => {
      loading = null;
      throw error;
    });
  return loading;
}

export function search(index: MiniSearch<Section>, query: string, limit: number): Hit[] {
  const words = query.trim();
  if (!words) return [];
  return index
    .search(words)
    .slice(0, limit)
    .map((result: SearchResult) => result as unknown as Hit);
}

/** A short piece of the section's text around the first word of the query. */
export function snippet(text: string, query: string, length = 160): string {
  const word = query.trim().split(/\s+/)[0]?.toLowerCase() ?? "";
  const at = word ? text.toLowerCase().indexOf(word) : -1;
  const start = Math.max(0, at - 40);
  const piece = text.slice(start, start + length);
  return `${start > 0 ? "…" : ""}${piece}${start + length < text.length ? "…" : ""}`;
}
