// The documentation site. Its pages are the repository's own Markdown (site.config.mjs lists them), read in place;
// the API reference is rendered from openapi.json by scripts/prepare.mjs. Nothing here is part of the product.
import type { Config } from "@docusaurus/types";
import type * as Preset from "@docusaurus/preset-classic";
import { themes } from "prism-react-renderer";
import { readdirSync, readFileSync } from "node:fs";
import repoLinks from "./plugins/repo-links.mjs";
import { parseFrontMatter } from "./plugins/description.mjs";
import {
  baseUrl,
  docsVersion,
  gitRef,
  publishedFiles,
  repoRoot,
  repository,
} from "./site.config.mjs";

const published = publishedFiles();
// The API pages scripts/prepare.mjs rendered, which run before the build.
const generated = readdirSync(new URL("./generated/api/", import.meta.url))
  .filter((name) => name.endsWith(".md"))
  .map((name) => `site/generated/api/${name}`);
const released: string[] = JSON.parse(readFileSync(new URL("./versions.json", import.meta.url), "utf8"));

const remarkPlugins = [[repoLinks, { repoRoot, published: [...published, ...generated], repository, gitRef }]];

const config: Config = {
  title: "TensorQuay Agent",
  tagline: "A self-hosted AI agent server: every task gets its own sandboxed computer, with local or cloud models.",
  favicon: "img/logo.svg",
  url: "https://agent.tensorquay.com",
  baseUrl,
  trailingSlash: false,
  onBrokenLinks: "throw",
  onBrokenAnchors: "throw",
  onDuplicateRoutes: "throw",
  noIndex: docsVersion === "main",
  staticDirectories: ["generated/static"],
  markdown: {
    format: "detect",
    parseFrontMatter,
    hooks: { onBrokenMarkdownLinks: "throw", onBrokenMarkdownImages: "throw" },
  },
  i18n: { defaultLocale: "en", locales: ["en"] },
  presets: [
    [
      "classic",
      {
        docs: {
          path: "..",
          include: [...published, ...generated],
          routeBasePath: "/",
          sidebarPath: "./sidebars.ts",
          // The API pages are rendered from openapi.json, which is where they are edited.
          editUrl: ({ docPath }) =>
            docPath.startsWith("site/generated/")
              ? `${repository}/edit/main/crates/tqa-gateway/openapi.json`
              : `${repository}/edit/main/${docPath}`,
          beforeDefaultRemarkPlugins: remarkPlugins,
          showLastUpdateTime: false,
        },
        blog: false,
        theme: { customCss: "./src/css/custom.css" },
        sitemap: { lastmod: null },
      } satisfies Preset.Options,
    ],
  ],
  plugins: [
    "./plugins/search/index.mjs",
  ],
  themeConfig: {
    colorMode: { respectPrefersColorScheme: true },
    navbar: {
      title: "TensorQuay Agent",
      logo: { alt: "", src: "img/mark.svg", className: "navbar-mark" },
      items: [
        { type: "docSidebar", sidebarId: "guide", position: "left", label: "Docs" },
        { type: "docSidebar", sidebarId: "api", position: "left", label: "API" },
        { to: "/CHANGELOG", label: "Releases", position: "left" },
        // With earlier releases kept (versions.json), a menu of every version; otherwise the one version this build is.
        released.length
          ? {
              type: "dropdown",
              label: docsVersion === "main" ? "main (unreleased)" : `v${docsVersion}`,
              position: "right",
              className: "navbar-version",
              items: [
                ...released.map((version) => ({ label: `v${version}`, href: `pathname:///v${version}/` })),
                { label: "main (unreleased)", href: "pathname:///next/" },
              ],
            }
          : {
              type: "html",
              position: "right",
              className: "navbar-version",
              value: docsVersion === "main" ? "main (unreleased)" : `v${docsVersion}`,
            },
        { type: "search", position: "right" },
        { href: repository, label: "GitHub", position: "right" },
      ],
    },
    footer: {
      style: "light",
      links: [
        {
          title: "Docs",
          items: [
            { label: "Get started", to: "/docs/get-started" },
            { label: "Install guide", to: "/deploy" },
            { label: "User guide", to: "/docs/user-guide" },
            { label: "Administrator's guide", to: "/docs/admin-guide" },
          ],
        },
        {
          title: "Developers",
          items: [
            { label: "Your first API call", to: "/docs/developers/first-api-call" },
            { label: "API reference", to: "/api" },
            { label: "Protocol reference", to: "/docs/protocol-reference" },
          ],
        },
        {
          title: "Project",
          items: [
            { label: "GitHub", href: repository },
            { label: "Releases", to: "/CHANGELOG" },
            { label: "Contributing", href: `${repository}/blob/main/CONTRIBUTING.md` },
          ],
        },
      ],
      copyright: "TensorQuay Agent is open source under the Apache License 2.0.",
    },
    docs: { sidebar: { hideable: true } },
    tableOfContents: { minHeadingLevel: 2, maxHeadingLevel: 3 },
    prism: { theme: themes.github, darkTheme: themes.dracula, additionalLanguages: ["bash", "toml", "json"] },
  } satisfies Preset.ThemeConfig,
};

export default config;
