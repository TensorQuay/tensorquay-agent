// What the site is built from: the repository's own Markdown, read where it lives so that every pull request keeps
// code and documents together. Shared by the site's configuration, its scripts and the link check.
import { readdirSync, statSync } from "node:fs";
import { join, relative, resolve } from "node:path";
import { fileURLToPath } from "node:url";

export const siteDir = fileURLToPath(new URL(".", import.meta.url));
export const repoRoot = resolve(siteDir, "..");
export const generatedDir = join(siteDir, "generated");
export const repository = "https://github.com/TensorQuay/tensorquay-agent";

/** The folders and files of the repository the site publishes, relative to its root. */
export const sources = [
  "docs/get-started.md",
  "deploy/README.md",
  "docs/user-guide",
  "docs/admin-guide",
  "docs/developers",
  "docs/help",
  "docs/protocol-reference.md",
  "CHANGELOG.md",
];

/** Every published Markdown file, relative to the repository root, with "/" separators. */
export function publishedFiles() {
  const files = [];
  for (const source of sources) {
    const path = join(repoRoot, source);
    if (statSync(path).isDirectory()) {
      for (const name of readdirSync(path).sort()) {
        if (name.endsWith(".md")) files.push(relative(repoRoot, join(path, name)).split("\\").join("/"));
      }
    } else {
      files.push(source);
    }
  }
  return files;
}

/**
 * The version this build is for: "main" (unreleased) unless the release job names one. A release's site is served
 * under its own path (base_url "/v18.2/"), the newest at the root; versions.json lists the released ones.
 */
export const docsVersion = process.env.TQA_DOCS_VERSION ?? "main";
export const baseUrl = process.env.TQA_DOCS_BASE_URL ?? "/";
/** The Git ref links to files that are not on the site point at: the release's tag, or main. */
export const gitRef = process.env.TQA_DOCS_GIT_REF ?? "main";
