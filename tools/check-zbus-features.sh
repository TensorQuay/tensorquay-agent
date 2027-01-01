#!/usr/bin/env bash
# G-05-zbus (ADR-0017 point 9, 1 Jan 2027): RUSTSEC-2026-0752 (a deadlock in a D-Bus service) is ignored only while
# zbus is built without the feature `service`, which alone compiles its services, and only for the version we lock now.
set -euo pipefail
expected="zbus v6.10.0 comms,core,proxy,tokio"
found=$(cargo tree -q --locked --workspace --all-features -e normal,build,dev -i zbus --depth 0 --prefix none -f '{p} {f}')
if [[ $found != "$expected" ]]; then
    printf 'G-05-zbus: found "%s", not "%s"; the advisory ignore goes with either change (ADR-0017 point 9)\n' \
        "${found:-nothing}" "$expected" >&2
    exit 1
fi
echo "G-05-zbus: zbus is built without its service part (${expected#zbus })"
