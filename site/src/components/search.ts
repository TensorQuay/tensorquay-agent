// Loads the site's search index once; the searching itself is in search-core.mjs.
import type MiniSearch from "minisearch";
import { createIndex, type Section } from "./search-core.mjs";

export { find, sentence, type Hit, type Section } from "./search-core.mjs";

let loading: Promise<MiniSearch<Section>> | null = null;

export function loadIndex(baseUrl: string): Promise<MiniSearch<Section>> {
  loading ??= fetch(`${baseUrl}search-index.json`)
    .then((answer) => {
      if (!answer.ok) throw new Error(`search index: ${answer.status}`);
      return answer.json() as Promise<Section[]>;
    })
    .then(createIndex)
    .catch((error: unknown) => {
      loading = null;
      throw error;
    });
  return loading;
}

/** Where a hit is: its breadcrumb and page, and an API operation's method and path. */
export function whereOf(hit: { crumb: string; page: string; heading: string; path: string }): string {
  return [hit.crumb, hit.heading ? hit.page : "", hit.path].filter(Boolean).join(" › ");
}
