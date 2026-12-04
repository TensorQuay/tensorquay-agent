// The site's search: after the build, every page's article is cut into sections at its h2 and h3 headings and
// written to search-index.json, which the search box loads on first use and searches in the browser (MiniSearch).
// No service and no network.
//
// Each section has a kind, which ranks it: a guide's section (prose first, its tables and code as "extra"), a
// release's entry in the changelog, an API
// operation (its title, method and path, and its description, never its parameter or response tables), or a schema
// (its name and description only).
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
      // A table's header row repeats on every table: it is not what anyone searches for.
      else if (node.type === "tag" && node.name !== "thead") parts.push(textOf($, node));
    });
  return parts.join(" ");
}

function clean(value) {
  return value
    .replace(/\u200b/g, "")
    .replace(/\s+/g, " ")
    .replace(/\s+([.,;:)])/g, "$1")
    .replace(/\(\s+/g, "(")
    .trim();
}

// The API pages' fixed lines, which every operation has: left out of its text.
const API_BOILERPLATE = /^(Sign-in:|Parameters$|Request body|Responses$|application\/|text\/|multipart\/)/;

function kindOf(route) {
  if (route === "api/schemas") return "schema";
  if (route === "api" || route.startsWith("api/")) return "api";
  if (route === "CHANGELOG") return "release";
  return "guide";
}

/** The sections of one built page: its title, its breadcrumb and, for each heading, the text below it. */
export function sectionsOf(html, url, route) {
  const $ = load(html);
  const article = $("article .markdown").first();
  if (!article.length) return [];
  const kind = kindOf(route);
  article.find("a.hash-link").remove();
  const page = clean(article.find("h1").first().text()) || clean($("title").text().split("|")[0]);
  const crumb = $("nav[aria-label='Breadcrumbs'] li")
    .map((_, item) => clean($(item).text()))
    .get()
    .filter(Boolean)
    .slice(0, -1)
    .join(" › ");
  const sections = [];
  let current = { heading: "", anchor: "", path: "", text: [], extra: [] };
  const flush = () => {
    const text = clean(current.text.join(" "));
    const extra = clean(current.extra.join(" "));
    // A heading with nothing of its own below it (its h3s follow) is found through them.
    if (text || extra) {
      sections.push({
        url: current.anchor ? `${url}#${current.anchor}` : url,
        kind,
        page,
        heading: current.heading,
        path: current.path,
        crumb,
        text,
        extra,
      });
    }
  };
  article.children().each((_, element) => {
    const tag = element.tagName?.toLowerCase();
    if (tag === "h1" || tag === "header") return;
    if (tag === "h2" || tag === "h3") {
      flush();
      current = { heading: clean($(element).text()), anchor: $(element).attr("id") ?? "", path: "", text: [], extra: [] };
      return;
    }
    const value = clean(textOf($, element));
    if (!value) return;
    if (kind === "guide") {
      (tag === "table" || tag === "pre" || /theme-code-block|codeBlockContainer/.test(element.attribs?.class ?? "") ? current.extra : current.text).push(
        value,
      );
      return;
    }
    // API and schema pages: prose only. An operation's first line is its method and path.
    if (tag !== "p" || API_BOILERPLATE.test(value)) return;
    if (kind === "api" && !current.path && /^(GET|PUT|POST|PATCH|DELETE) \//.test(value)) {
      current.path = value;
      return;
    }
    current.text.push(value);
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
        const route = path.replace(/(^|\/)index\.html$/, "$1").replace(/\.html$/, "").replace(/\/$/, "");
        for (const section of sectionsOf(readFileSync(file, "utf8"), `${baseUrl}${route}`, route)) {
          documents.push({ id: documents.length, ...section });
        }
      }
      writeFileSync(join(outDir, "search-index.json"), JSON.stringify(documents));
      console.log(`Search: ${documents.length} sections indexed`);
    },
  };
}
