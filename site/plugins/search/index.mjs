// The site's search: after the build, every page's article is cut into sections at its h2 and h3 headings and
// written to search-index.json, which the search box loads on first use and searches in the browser (MiniSearch).
// No service and no network.
import { readFileSync, readdirSync, statSync, writeFileSync } from "node:fs";
import { join, relative } from "node:path";
import { load } from "cheerio";

function htmlFiles(directory) {
  return readdirSync(directory).flatMap((name) => {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) return htmlFiles(path);
    return name.endsWith(".html") ? [path] : [];
  });
}

/** An element's text with a space between its parts, so table cells and list items never run together. */
function textOf($, element) {
  const parts = [];
  $(element)
    .contents()
    .each((_, node) => {
      if (node.type === "text") parts.push(node.data);
      // A table's header row repeats on every operation of the API pages: it is not what anyone searches for.
      else if (node.type === "tag" && node.name !== "thead") parts.push(textOf($, node));
    });
  return parts.join(" ");
}

function clean(value) {
  return value.replace(/\u200b/g, "").replace(/\s+/g, " ").trim();
}

/** The sections of one built page: its title, its breadcrumb and, for each heading, the text below it. */
export function sectionsOf(html, url) {
  const $ = load(html);
  const article = $("article .markdown").first();
  if (!article.length) return [];
  const page = clean(article.find("h1").first().text()) || clean($("title").text().split("|")[0]);
  const crumb = $("nav[aria-label='Breadcrumbs'] li")
    .map((_, item) => clean($(item).text()))
    .get()
    .filter(Boolean)
    .slice(0, -1)
    .join(" › ");
  const sections = [];
  let current = { heading: "", anchor: "", text: [] };
  const flush = () => {
    const text = clean(current.text.join(" "));
    if (text || current.heading) {
      sections.push({
        url: current.anchor ? `${url}#${current.anchor}` : url,
        page,
        heading: current.heading,
        crumb,
        text,
      });
    }
  };
  article.find("a.hash-link").remove();
  article.children().each((_, element) => {
    const tag = element.tagName?.toLowerCase();
    if (tag === "h1") return;
    if (tag === "h2" || tag === "h3") {
      flush();
      current = { heading: clean($(element).text()), anchor: $(element).attr("id") ?? "", text: [] };
      return;
    }
    current.text.push(textOf($, element));
  });
  flush();
  return sections;
}

export default function searchPlugin() {
  return {
    name: "tqa-search",
    async postBuild({ outDir, baseUrl }) {
      const documents = [];
      for (const file of htmlFiles(outDir)) {
        const path = relative(outDir, file).split("\\").join("/");
        if (path === "404.html" || path === "search.html" || path === "search/index.html") continue;
        const route = path.replace(/(^|\/)index\.html$/, "$1").replace(/\.html$/, "");
        for (const section of sectionsOf(readFileSync(file, "utf8"), `${baseUrl}${route}`)) {
          documents.push({ id: documents.length, ...section });
        }
      }
      writeFileSync(join(outDir, "search-index.json"), JSON.stringify(documents));
      console.log(`Search: ${documents.length} sections indexed`);
    },
  };
}
