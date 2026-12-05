#!/usr/bin/env bash
# Adds microVMs beside Docker to an installation made by deploy/install.sh: the release's VM host image, the guest
# kernel built on this computer (never published), and the gateway restarted with both (deploy/firecracker/README.md).
# Usage: deploy/microvms.sh [--install-dir DIR] [--dry-run] [VERSION]   (--help for more)
set -euo pipefail
cd "$(dirname "$0")/.."
if ! command -v python3 > /dev/null || ! command -v docker > /dev/null; then
  echo "Python 3 and Docker are required, as for deploy/install.sh." >&2
  exit 2
fi
umask 077
exec python3 deploy/tools/microvms.py "$@"
