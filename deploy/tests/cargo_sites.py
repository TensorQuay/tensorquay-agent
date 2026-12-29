"""E2E-NET-004: cargo gets a crate with the sites of the ready-made list alone. The Workstation has no cargo, so this asks the
list's sites only: the Rust image the build pins, behind a proxy that lets those hosts through on 443 and nothing else. The
hosts are read out of the gateway's own list. Needs Docker and the internet.

Usage: TQA_DOCKER_TESTS=1 python3 deploy/tests/cargo_sites.py"""
import os
from pathlib import Path
import re
import select
import socket
import socketserver
import subprocess
import threading

import demo_ux

ROOT = Path(__file__).resolve().parents[2]
CARGO = ("cd /tmp && mkdir -p probe/src && cd probe && printf '[package]\\nname=\"probe\"\\nversion=\"0.1.0\"\\n[dependencies]\\n"
         "itoa=\"1\"\\n' > Cargo.toml && : > src/lib.rs && CARGO_HOME=/tmp/home CARGO_NET_RETRY=0 cargo fetch 2>&1 | tail -n 5; "
         "ls /tmp/home/registry/cache/*/*.crate")

CRATE = re.compile(r"itoa-[0-9.]+\.crate")


def listed():
    """The hosts of the package list, as crates/tqa-gateway/src/settings/egress_presets.rs has them."""
    text = (ROOT / "crates/tqa-gateway/src/settings/egress_presets.rs").read_text()
    body = text[text.index('"package_registries"'):text.index('"code_hosting"', text.index('"package_registries"'))]
    return set(re.findall(r'\("([a-z0-9.-]+)", HTTPS\)', body))


class Proxy(socketserver.StreamRequestHandler):
    allowed, asked = set(), []

    def handle(self):
        method, target, _ = self.rfile.readline().decode().split(" ", 2)
        while self.rfile.readline().strip():
            pass
        host, _, port = target.partition(":")
        good = method == "CONNECT" and port == "443" and host in self.allowed
        type(self).asked.append((host, good))
        if not good:
            self.wfile.write(b"HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\n\r\n")
            return
        with socket.create_connection((host, 443), timeout=30) as there:
            self.wfile.write(b"HTTP/1.1 200 OK\r\n\r\n")
            both = [self.connection, there]
            while True:
                ready, _, _ = select.select(both, [], [], 60)
                if not ready:
                    return
                for side in ready:
                    data = side.recv(65536)
                    if not data:
                        return
                    (there if side is self.connection else self.connection).sendall(data)


def fetch(image, allowed):
    """What cargo said behind a proxy that lets only `allowed` through, and the hosts it asked for."""
    handler = type("Allowing", (Proxy,), {"allowed": allowed, "asked": []})
    with socketserver.ThreadingTCPServer((demo_ux.lan_host(os.environ), 0), handler) as server:
        threading.Thread(target=server.serve_forever, daemon=True).start()
        address = "http://{}:{}".format(*server.server_address)
        done = subprocess.run(["docker", "run", "--rm", "--user", "1000:1000", "-e", "HTTPS_PROXY=" + address,
                               "-e", "HTTP_PROXY=" + address, "--entrypoint", "sh", image, "-c", CARGO],
                              capture_output=True, text=True, timeout=240)
        server.shutdown()
    return done.stdout + done.stderr, handler.asked


def main():
    if os.environ.get("TQA_DOCKER_TESTS") != "1":
        raise SystemExit("Docker tests require TQA_DOCKER_TESTS=1")
    image = re.search(r"FROM (rust:\S+@sha256:[0-9a-f]{64})", (ROOT / "images/gateway/Dockerfile").read_text())[1]
    said, asked = fetch(image, set())
    assert asked and not CRATE.search(said), "no site let through, and cargo asked {} and said: {}".format(asked, said[-300:])
    said, asked = fetch(image, listed())
    print("cargo asked: {}\n{}".format(sorted(set(asked)), said.strip()[-600:]), flush=True)
    assert all(good for _, good in asked), "cargo wants a site that isn't on the list"
    assert CRATE.search(said), "no crate came"
    print("E2E-NET-004: cargo fetched a crate with the ready-made list's sites alone", flush=True)


if __name__ == "__main__":
    main()
