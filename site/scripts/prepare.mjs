// Prepares what the site build reads besides the repository's Markdown: the brand files, and the API reference
// rendered from crates/tqa-gateway/openapi.json (one page per group of operations, one schemas page). Everything goes
// to site/generated/, which is never committed. No network.
import { copyFileSync, mkdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { generatedDir, repoRoot } from "../site.config.mjs";
import { renderApi } from "./api-pages.mjs";

rmSync(generatedDir, { recursive: true, force: true });
const staticDir = join(generatedDir, "static");
mkdirSync(join(staticDir, "img"), { recursive: true });
mkdirSync(join(staticDir, "fonts"), { recursive: true });
for (const name of ["mark.svg", "logo.svg"]) copyFileSync(join(repoRoot, "brand", name), join(staticDir, "img", name));
for (const name of ["space-grotesk-regular.woff2", "space-grotesk-bold.woff2", "ibm-plex-mono-regular.woff2"]) {
  copyFileSync(join(repoRoot, "brand", "fonts", name), join(staticDir, "fonts", name));
}

const specPath = join(repoRoot, "crates", "tqa-gateway", "openapi.json");
const spec = JSON.parse(readFileSync(specPath, "utf8"));
mkdirSync(join(staticDir, "api"), { recursive: true });
copyFileSync(specPath, join(staticDir, "api", "openapi.json"));

const apiDir = join(generatedDir, "api");
mkdirSync(apiDir, { recursive: true });
const { pages, operations } = renderApi(spec);
for (const [name, text] of pages) writeFileSync(join(apiDir, name), text);
console.log(`API reference: ${operations} operations on ${pages.size} pages`);
