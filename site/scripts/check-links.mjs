// The link check, without network:
// 1. the built site: every internal href and src names a built file, and every #fragment an id on that page; a link
//    to a repository file on GitHub names a file or folder that exists in this checkout;
// 2. the repository's Markdown as GitHub shows it (README.md and every published page): every relative link names a
//    file that exists, and every #fragment on a Markdown file a heading of it.
// Usage: node scripts/check-links.mjs [build directory]. Exits 1 on any broken link.
import { existsSync, readFileSync, readdirSync, statSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { load } from "cheerio";
import GithubSlugger from "github-slugger";
import { baseUrl, publishedFiles, repoRoot, repository, siteDir } from "../site.config.mjs";

const buildDir = resolve(siteDir, process.argv[2] ?? "build");
// The other versions' sites (the version menu's links) are separate builds, served beside this one.
const released = JSON.parse(readFileSync(join(siteDir, "versions.json"), "utf8"));
const otherVersions = new Set([...released.map((version) => `/v${version}/`), "/next/"]);
const problems = [];
const external = new Map();

function walk(directory, suffix) {
  return readdirSync(directory).flatMap((name) => {
    const path = join(directory, name);
    if (statSync(path).isDirectory()) return walk(path, suffix);
    return name.endsWith(suffix) ? [path] : [];
  });
}

// 1. The built site.
const idsCache = new Map();
function idsOf(file) {
  if (!idsCache.has(file)) {
    const $ = load(readFileSync(file, "utf8"));
    idsCache.set(file, new Set($("[id]").map((_, element) => $(element).attr("id")).get()));
  }
  return idsCache.get(file);
}

function builtFile(path) {
  const decoded = decodeURIComponent(path);
  const inside = decoded.startsWith(baseUrl) ? decoded.slice(baseUrl.length) : null;
  if (inside === null) return null;
  const base = join(buildDir, inside);
  for (const candidate of [base, `${base}.html`, join(base, "index.html")]) {
    if (existsSync(candidate) && statSync(candidate).isFile()) return candidate;
  }
  return undefined;
}

const pages = walk(buildDir, ".html").filter((file) => !relative(buildDir, file).startsWith("__"));
let internal = 0;
for (const page of pages) {
  const $ = load(readFileSync(page, "utf8"));
  const name = `/${relative(buildDir, page)}`;
  $("a[href], link[href], script[src], img[src]").each((_, element) => {
    const raw = $(element).attr("href") ?? $(element).attr("src");
    if (!raw || raw.startsWith("mailto:") || raw.startsWith("data:")) return;
    const url = new URL(raw, `https://site.invalid${baseUrl}${relative(buildDir, page)}`);
    if (url.host !== "site.invalid") {
      external.set(url.host, (external.get(url.host) ?? 0) + 1);
      const prefix = `${repository}/`;
      if (url.href.startsWith(prefix)) {
        const match = url.pathname.match(/^\/[^/]+\/[^/]+\/(blob|tree|edit)\/[^/]+\/(.+)$/);
        if (match && !existsSync(join(repoRoot, decodeURIComponent(match[2])))) {
          problems.push(`${name}: ${raw} names a repository file that does not exist`);
        }
      }
      return;
    }
    if (otherVersions.has(url.pathname)) return;
    internal += 1;
    const target = url.pathname === `${baseUrl}${relative(buildDir, page)}` ? page : builtFile(url.pathname);
    if (target === null) {
      problems.push(`${name}: ${raw} is outside the site's base path`);
      return;
    }
    if (target === undefined) {
      problems.push(`${name}: ${raw} names no built file`);
      return;
    }
    const fragment = decodeURIComponent(url.hash.slice(1));
    if (fragment && target.endsWith(".html") && !idsOf(target).has(fragment)) {
      problems.push(`${name}: ${raw} names no anchor on its page`);
    }
  });
}

// 2. The repository's Markdown as GitHub shows it.
const headingsCache = new Map();
function headingsOf(file) {
  if (!headingsCache.has(file)) {
    const slugger = new GithubSlugger();
    const anchors = new Set();
    let fenced = false;
    for (const line of readFileSync(file, "utf8").split("\n")) {
      if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
      const heading = !fenced && line.match(/^#{1,6}\s+(.+?)\s*#*\s*$/);
      if (heading) {
        const plain = heading[1]
          .replace(/\[([^\]]*)\]\([^)]*\)/g, "$1")
          .replace(/<[^>]+>/g, "")
          .replace(/[*_`]/g, "");
        anchors.add(slugger.slug(plain));
      }
    }
    headingsCache.set(file, anchors);
  }
  return headingsCache.get(file);
}

const sources = ["README.md", ...publishedFiles()];
let markdownLinks = 0;
for (const source of sources) {
  const file = join(repoRoot, source);
  let fenced = false;
  readFileSync(file, "utf8")
    .split("\n")
    .forEach((line, index) => {
      if (/^\s*(```|~~~)/.test(line)) fenced = !fenced;
      if (fenced) return;
      const withoutCode = line.replace(/`[^`]*`/g, "");
      for (const match of withoutCode.matchAll(/\]\(([^)\s]+)(?:\s+"[^"]*")?\)/g)) {
        const url = match[1];
        if (/^[a-z][a-z0-9+.-]*:/i.test(url)) continue;
        markdownLinks += 1;
        const [path, fragment] = url.split("#");
        const target = path ? resolve(dirname(file), decodeURI(path)) : file;
        const where = `${source}:${index + 1}`;
        if (!existsSync(target)) {
          problems.push(`${where}: ${url} names no file`);
        } else if (fragment && target.endsWith(".md") && !headingsOf(target).has(fragment)) {
          problems.push(`${where}: ${url} names no heading of ${relative(repoRoot, target)}`);
        }
      }
    });
}

console.log(`Built site: ${pages.length} pages, ${internal} internal links and assets checked`);
console.log(`Markdown on GitHub: ${markdownLinks} relative links in ${sources.length} files checked`);
console.log(
  `External links by host: ${[...external.entries()]
    .sort((a, b) => b[1] - a[1])
    .map(([host, count]) => `${host} ${count}`)
    .join(", ")}`,
);
if (problems.length) {
  console.log(`${problems.length} broken:`);
  for (const problem of problems) console.log(`  ${problem}`);
  process.exit(1);
}
console.log("No broken links.");
