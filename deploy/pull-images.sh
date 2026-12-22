#!/usr/bin/env bash
# Pulls a release's prebuilt images (deploy/README.md, "0. Build or pull the images") from the GitHub Container
# Registry, pins each by the digest it resolves to, tags the runtimes as deploy/build-images.sh does, and prints the
# three `export` lines step 1 uses. Nothing is built or pushed. Each image is one index for amd64 and arm64, so Docker
# pulls the host's own architecture (arm64 on a Mac with Apple silicon).
# Usage: deploy/pull-images.sh [--workstation] [--desktop] [--fake-model] [--microvms] [VERSION]
#   VERSION        the release, for example 18.0.0; by default the release tag this checkout is on
#   --workstation  also the Workstation environment (Python, Node, Go and a browser; about 3.0 GB)
#   --desktop      also the Desktop environment: the Workstation with a desktop the agent sees and operates (ADR-0039;
#                  pulls the Workstation too)
#   --fake-model   also the scripted test model (a few MB), tagged tqa-fake-model:local as the installer runs it,
#                  for a first try without a model server (REL-U-014)
#   --microvms     also the VM host image for microVMs beside Docker (Firecracker; amd64 only), tagged tqa-vmm:local;
#                  deploy/microvms.sh pins it in [firecracker] and builds the guest kernel on this computer
# TQA_IMAGE_REGISTRY names another registry or mirror holding the same names (default ghcr.io/tensorquay).
set -euo pipefail
cd "$(dirname "$0")/.."

usage="usage: deploy/pull-images.sh [--workstation] [--desktop] [--fake-model] [--microvms] [VERSION]"
registry="${TQA_IMAGE_REGISTRY:-ghcr.io/tensorquay}"
workstation=0
desktop=0
fake_model=0
microvms=0
version=""
for arg in "$@"; do
  case "$arg" in
    --workstation) workstation=1 ;;
    --desktop) desktop=1; workstation=1 ;;
    --fake-model) fake_model=1 ;;
    --microvms) microvms=1 ;;
    -*) echo "$usage" >&2; exit 2 ;;
    *)
      if [ -n "$version" ]; then echo "$usage" >&2; exit 2; fi
      version="${arg#v}"
      ;;
  esac
done
if [ -z "$version" ]; then
  tag="$(git describe --tags --exact-match 2>/dev/null || true)"
  version="${tag#v}"
fi
if ! [[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]]; then
  echo "name the release to pull, for example: deploy/pull-images.sh 18.0.0 (this checkout is on no release tag)" >&2
  exit 2
fi

# Firecracker runs on x86-64 only (images/vmm/Dockerfile's arch check): said before anything is pulled.
if [ "$microvms" = 1 ]; then
  arch="$(docker version --format '{{.Server.Arch}}' 2>/dev/null || true)"
  if [ "$arch" != amd64 ]; then
    echo "microVMs (Firecracker) run on amd64 (x86-64) computers only, and this Docker is ${arch:-unknown}: tasks run" \
      "in Docker containers here, the default." >&2
    exit 2
  fi
fi

# A registry that didn't answer in time, dropped the connection or was briefly unavailable (502, 503, 504), in the
# container engine's words: the pull is tried once more after 10 s (REL-U-018; 18.4.0's release check met one such
# timeout, and the registry answered at once a minute later). Any other failure (no such release, no access) is final
# at once. deploy/tools/shell.py's TRANSIENT_PULL holds the same words, for the installer's and deploy/microvms.sh's
# own pulls.
transient='timeout awaiting response headers|TLS handshake timeout|Client\.Timeout exceeded'
transient+='|i/o timeout|context deadline exceeded|request canceled while waiting for connection'
transient+='|connection reset by peer|unexpected EOF'
transient+='|502 Bad Gateway|503 Service Unavailable|504 Gateway Timeout'

# pull_image REF: docker pull, once more on a transient failure (said on stderr, which the installer shows if it fails).
pull_image() {
  local failed
  if failed="$(docker pull --quiet "$1" 2>&1 > /dev/null)"; then
    return 0
  fi
  if ! grep -qE "$transient" <<< "$failed"; then
    printf '%s\n' "$failed" >&2
    return 1
  fi
  printf '%s\n' "$failed" "pulling $1: the image registry didn't answer in time; trying once more in 10 s" >&2
  sleep 10
  docker pull --quiet "$1" > /dev/null
}

# pull NAME [LOCAL_TAG...]: pulls tensorquay-agent-NAME:VERSION, tags it locally, and sets `pinned` to its digest form.
pinned=""
pull() {
  local repository="$registry/tensorquay-agent-$1"
  shift
  echo "== $(date +%T) pulling $repository:$version"
  pull_image "$repository:$version"
  pinned="$(docker image inspect --format '{{range .RepoDigests}}{{println .}}{{end}}' "$repository:$version" \
    | grep -m 1 -F "$repository@sha256:" || true)"
  if [ -z "$pinned" ]; then
    echo "$repository:$version has no digest from the registry; it was not pulled from $registry" >&2
    exit 1
  fi
  local tag
  for tag in "$@"; do
    docker tag "$pinned" "$tag"
  done
}

# tqa-runtime:minimal, :workstation and :desktop are the canonical tags: the gateway registers the image each one names
# as that built-in environment (with its labels), exactly as for built images. :base stays for existing settings.
pull runtime tqa-runtime:base tqa-runtime:minimal
pull gateway
gateway="$pinned"
pull web
web="$pinned"
if [ "$workstation" = 1 ]; then
  pull workstation tqa-runtime:workstation
fi
if [ "$desktop" = 1 ]; then
  pull desktop tqa-runtime:desktop
fi
if [ "$fake_model" = 1 ]; then
  pull fake-model tqa-fake-model:local
fi
if [ "$microvms" = 1 ]; then
  pull vmm tqa-vmm:local
fi

echo "== $(date +%T) done. For step 1:"
echo "export TQA_RUNTIME_IMAGE='$(docker image inspect --format '{{.Id}}' tqa-runtime:base)'"
echo "export TQA_GATEWAY_IMAGE='$gateway'"
echo "export TQA_WEB_IMAGE='$web'"
if [ "$workstation" = 1 ]; then
  echo "# Workstation is registered as an environment by itself at the gateway's next start (tqa-runtime:workstation)."
  echo "# An installation that runs already: deploy/README.md, Adding Desktop or Workstation to an installation."
fi
if [ "$desktop" = 1 ]; then
  echo "# Desktop is registered the same way (tqa-runtime:desktop)."
fi
if [ "$microvms" = 1 ]; then
  echo "# The VM host image for microVMs beside Docker (tqa-vmm:local): deploy/microvms.sh pins its ID in" \
    "[firecracker]."
fi
