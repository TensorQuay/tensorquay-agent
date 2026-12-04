// A remark plugin: a relative link to a repository file that is not on the site (an ADR, a source file, the
// licence) is pointed at that file on GitHub, so the page's links work in both places. A link to a published page is
// left for the site's own resolver, which checks it.
import { existsSync, statSync } from "node:fs";
import { dirname, relative, resolve } from "node:path";
import { visit } from "unist-util-visit";

const SCHEME = /^[a-z][a-z0-9+.-]*:/i;

export default function repoLinks({ repoRoot, published, repository, gitRef }) {
  const onSite = new Set(published);
  return (tree, file) => {
    if (!file.path) return;
    const from = dirname(file.path);
    visit(tree, ["link", "definition"], (node) => {
      const url = node.url ?? "";
      if (!url || url.startsWith("#") || url.startsWith("/") || SCHEME.test(url)) return;
      const hash = url.indexOf("#");
      const path = decodeURI(hash === -1 ? url : url.slice(0, hash));
      const fragment = hash === -1 ? "" : url.slice(hash);
      const target = resolve(from, path);
      const inRepo = relative(repoRoot, target).split("\\").join("/");
      if (inRepo.startsWith("..") || onSite.has(inRepo) || !existsSync(target)) return;
      const kind = statSync(target).isDirectory() ? "tree" : "blob";
      node.url = `${repository}/${kind}/${gitRef}/${encodeURI(inRepo)}${fragment}`;
    });
  };
}
