#!/bin/sh
# Builds the documentation site from a clean checkout and checks its links; the site is then in site/build/.
# Installing the pinned packages needs the npm registry once; the build and the check need no network.
set -eu
cd "$(dirname "$0")"
pnpm install --frozen-lockfile
pnpm run site
