#!/usr/bin/env bash
# All probes, including the Docker version checks, use the same filtered environment.
set -euo pipefail
umask 077
if ! command -v python3 >/dev/null; then
  echo "Install Python 3 and try again. Nothing was changed." >&2
  exit 2
fi
exec python3 -B "${BASH_SOURCE[0]%/*}/tools/upgrade.py" "$@"
