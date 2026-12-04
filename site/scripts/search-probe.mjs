// Prints the top hits of the built site's search for some queries, as the search box ranks them.
// Usage: node scripts/search-probe.mjs [query ...]; with no query, a fixed set that covers each part of the site.
import { readFileSync } from "node:fs";
import { join } from "node:path";
import { siteDir } from "../site.config.mjs";
import { createIndex, find, sentence } from "../src/components/search-core.mjs";

const QUERIES = [
  "idempotency key",
  "api token",
  "internet access",
  "upgrade",
  "skills",
  "share a workspace",
  "model route",
  "stop a task",
];
const sections = JSON.parse(readFileSync(join(siteDir, "build", "search-index.json"), "utf8"));
const index = createIndex(sections);
for (const query of process.argv.length > 2 ? process.argv.slice(2) : QUERIES) {
  console.log(`\n"${query}"`);
  find(index, query, { limit: 5 }).forEach((hit, rank) => {
    const where = [hit.heading ? hit.page : "", hit.path].filter(Boolean).join(" › ");
    const more = hit.more ? ` (+${hit.more} folded)` : "";
    console.log(`${rank + 1}. [${hit.kind}] ${hit.heading || hit.page}${where ? ` — ${where}` : ""}${more}`);
    console.log(`   ${sentence(hit.text, query, 160)}`);
  });
}
