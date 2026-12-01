# The documentation site

A static site built from the repository's own Markdown: the install guide (`deploy/README.md`), the user and
administrator's guides, the developer pages and help under `docs/`, the protocol reference and `CHANGELOG.md`. The
pages stay where they are, so a pull request changes code and documents together, and every link between them works
both on GitHub and on the site. The API reference is rendered from `crates/tqa-gateway/openapi.json` at build time.
Nothing here is part of the product or its images.

## Build

```sh
site/build.sh
```

It installs the pinned packages (`pnpm install --frozen-lockfile`; the only step that needs the network), renders the
API pages, builds the site into `site/build/` and runs the link check. `pnpm run serve` in `site/` then shows the built
site locally; `pnpm run start` serves a live preview while you edit.

| Part | Where |
|---|---|
| Which pages are published | `site.config.mjs` (`sources`) |
| The navigation | `sidebars.ts` |
| Links to repository files that are not pages (an ADR, a source file) | `plugins/repo-links.mjs` points them at GitHub |
| The API reference | `scripts/api-pages.mjs`, run by `scripts/prepare.mjs` into `generated/` (never committed) |
| Search | `plugins/search/` writes `search-index.json` after the build; the search box searches it in the browser |
| The link check | `scripts/check-links.mjs`: the built site, and the Markdown as GitHub shows it |

A new page is a Markdown file in one of the published folders, added to `sidebars.ts`. It needs no front matter: its
title is its first heading and its description its first paragraph.

## Versions

A build names the version it is: `TQA_DOCS_VERSION` (`main` unless set; a release's version, such as `18.3.1`, shows in
the header and lets search engines index the site, which a build of `main` asks them not to) and `TQA_DOCS_GIT_REF`
(the tag or commit that links to repository files point at). `TQA_DOCS_BASE_URL` serves it under a path other than the
root.

## Publishing

`.github/workflows/docs-site.yml` builds the site on every pull request that changes a published page, the API
document or the site, and publishes it to GitHub Pages at https://agent.tensorquay.com: a release tag publishes that
release's docs, and a run started by hand publishes the commit it runs on, named as the release given (for a docs fix
between releases). The site holds one version, the newest published. Keeping earlier releases' copies under
`/v<version>/` is for later: `versions.json`, empty today, would list them and turn the header's version into a menu.

## Licences

The site's packages are held to the product's licence policy (ADR-0017) with the web app's checker:
`pnpm run licenses` in `site/`. One package has no licence field, and its licence was read from its licence file
instead:

| Package | Why it is here | Its licence file | Licence |
|---|---|---|---|
| `require-like` 0.1.2 | Under `eval` 0.1.8, under `@docusaurus/core`; runs at build time only and never reaches a page | `node_modules/.pnpm/require-like@0.1.2/node_modules/require-like/License` (SHA-256 `c5ece09265dbd6335030832335dec72919b9ecfd4db126cb9bb9b8d023970304`): a 2011 copyright line for its author, then "Permission is hereby granted, free of charge, to any person obtaining a copy" | MIT |

Accepted on that evidence: the package declares no licence in its metadata, but it carries no other licence. Any new
finding is a reason to stop, not an addition to this table.

## Publishing

Not set up. The site is not published until the Product Owner decides to publish it.

## Advisories

The workflow fails on a high or critical advisory in the site's packages (`pnpm run audit`, the web app's bar). A fix
the site's packages don't take themselves is pinned in `pnpm-workspace.yaml` with its advisory; one that moves past the
range its dependent asks for is kept only if the built site comes out the same with it (1 Dec 2026: four pins, the
build byte for byte unchanged).
