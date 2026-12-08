# The per-sandbox VM host and rootfs builder (ADR-0006): Firecracker, the network and ext4 tools, the static guest
# init and the rootfs build script.
# Build from the repository root: docker build -f images/vmm/Dockerfile --target vmm -t tqa-vmm .

# Static guest init; the same toolchain image as the gateway, so the binary needs nothing from the guest's libc.
FROM rust:1.97.1-alpine@sha256:3c38f3f82c2f3d73da3b38e18d279393a04cb43ddded0e35088a8c3324d40900 AS vm-init-build
RUN apk add --no-cache musl-dev gcc binutils
WORKDIR /build
COPY Cargo.toml Cargo.lock rust-toolchain.toml ./
COPY crates ./crates
RUN cargo build --locked --release -p tqa-vm-init --bin tqa-vm-init && strip target/release/tqa-vm-init

# The one architecture decision (the only stage that reads the target architecture): the microVM backend is pinned and
# tested on x86_64 hosts with KVM only. On arm64 (Apple silicon under Docker Desktop has no KVM anyway) it says so
# plainly, before anything is downloaded. tools/test_check_images.py runs this stage's RUN; it runs
# on the build host (BUILDPLATFORM), so refusing a foreign architecture needs no emulation.
FROM --platform=$BUILDPLATFORM debian:trixie-slim@sha256:62bd423aeee912639ca8ee681c2b762cb3e25137e0a92b20be455898a9f034ad AS arch-check
ARG TARGETARCH
WORKDIR /arch
RUN test "${TARGETARCH:-amd64}" = amd64 || { echo "The microVM backend (Firecracker) is amd64-only; on ${TARGETARCH} use the Docker backend (the default), which needs no VM host image." >&2; exit 1; } \
    && echo x86_64 > machine

# Firecracker, built from the release tag's source with our patch (ADR-0006 amendment of 8 Dec 2026, PERF-012;
# images/vmm/firecracker/README.md): the `Async` engine runs on worker threads instead of io_uring, writable `Async`
# drives skip the host page cache, and no seccomp filter allows io_uring. The toolchain is the one Firecracker's
# rust-toolchain.toml pins (1.97.0), since a standard library change can make a system call its filters don't allow; a
# glibc build host with the musl target, as Firecracker's own build, since bindgen loads libclang from build scripts.
FROM rust:1.97.0-slim-trixie@sha256:686a437ead83701e8f871e66e838c3ec55f46b5fc235b025756396ac823bdc51 AS firecracker
# The build below is arch-check's machine; the pins are the x86_64 build's.
COPY --from=arch-check /arch/machine /tmp/machine
RUN test "$(cat /tmp/machine)" = x86_64
# The build tools from the vmm stage's signed snapshot (apt verifies every package hash). libseccomp (LGPL-2.1) is
# linked only into Firecracker's build script, which compiles the seccomp filters. The build below fails if any of it
# is in the binary; its pattern must first match the library itself, so the check cannot pass by matching nothing.
RUN printf '%s\n' \
    'deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/20261020T000000Z/ trixie main' \
    > /etc/apt/sources.list \
    && rm /etc/apt/sources.list.d/debian.sources \
    && apt-get -o APT::Update::Error-Mode=any -o Acquire::Retries=3 -o Acquire::http::Timeout=30 update \
    && apt-get -o Acquire::Retries=3 -o Acquire::http::Timeout=30 install -y --no-install-recommends \
       python3 ca-certificates musl-tools clang libclang-dev cmake make perl patch libseccomp-dev \
    && rm -rf /var/lib/apt/lists/* \
    && rustup target add x86_64-unknown-linux-musl \
    && for h in linux asm-generic; do ln -s /usr/include/$h /usr/include/x86_64-linux-musl/$h; done \
    && ln -s /usr/include/x86_64-linux-gnu/asm /usr/include/x86_64-linux-musl/asm
ARG FIRECRACKER_VERSION=v1.17.0
# The release tag's source archive, its SHA-256 pinned (the archive's tree is the tag's tree); the build fails on any
# other content. GitHub generates these archives: if it ever changes how, the build stops here until the pin is
# checked against the tag again (images/vmm/firecracker/README.md). The helper tries again after a network error
# (REL-U-012); a wrong file fails at once.
ARG FIRECRACKER_SOURCE_SHA256=1f61367c07266dc9caa5135d655ba532a3d6a994b9320eec85de5efcbd8a759f
WORKDIR /tmp/src
RUN --mount=type=bind,source=images/fetch.py,target=/tmp/fetch.py python3 /tmp/fetch.py \
      https://github.com/firecracker-microvm/firecracker/archive/refs/tags/${FIRECRACKER_VERSION}.tar.gz \
      /tmp/src/firecracker.tar.gz \
    && printf '%s  %s\n' "$FIRECRACKER_SOURCE_SHA256" firecracker.tar.gz | sha256sum -c \
    && tar --no-same-owner -xzf firecracker.tar.gz
COPY images/vmm/firecracker/ /tmp/patch/
# Cargo.lock pins every crate and its checksum (--locked), and its one git dependency (micro_http) by commit, which
# cargo's own git client fetches (Firecracker's config asks for the git program, which this stage does not install).
# Like the release binary, it keeps its symbols and carries no debug information.
ENV RUSTUP_TOOLCHAIN=1.97.0 CARGO_PROFILE_RELEASE_DEBUG=0 CARGO_PROFILE_RELEASE_STRIP=debuginfo \
    CARGO_NET_GIT_FETCH_WITH_CLI=false \
    CC_x86_64_unknown_linux_musl=musl-gcc \
    BINDGEN_EXTRA_CLANG_ARGS_x86_64_unknown_linux_musl=-I/usr/include/x86_64-linux-musl
RUN cd "firecracker-${FIRECRACKER_VERSION#v}" \
    && patch -p1 --forward --fuzz=0 --no-backup-if-mismatch < /tmp/patch/firecracker-block-threads.patch \
    && cargo build --locked --release -p firecracker --bin firecracker --target x86_64-unknown-linux-musl \
    && install -D -m 0755 build/cargo_target/x86_64-unknown-linux-musl/release/firecracker \
       /out/usr/local/bin/firecracker \
    && libseccomp="$(find /usr/lib -type f -name 'libseccomp.so.2*' | head -n 1)" \
    && grep -a -q -E 'seccomp_(init|rule_add|export_bpf)' "$libseccomp" \
    && if grep -a -q -E 'seccomp_(init|rule_add|export_bpf)' /out/usr/local/bin/firecracker; then \
         echo "libseccomp (LGPL) is in the Firecracker binary; it must stay a build tool only" >&2; exit 1; fi \
    && install -D -m 0644 -t /out/usr/share/doc/firecracker LICENSE NOTICE THIRD-PARTY \
       /tmp/patch/firecracker-block-threads.patch /tmp/patch/README.md \
    && mkdir -p /out/usr/local/lib/tqa \
    && printf '{\n  "version": "%s",\n  "source_sha256": "%s",\n  "patch_sha256": "%s",\n  "binary_sha256": "%s"\n}\n' \
       "$FIRECRACKER_VERSION" "$FIRECRACKER_SOURCE_SHA256" \
       "$(sha256sum /tmp/patch/firecracker-block-threads.patch | cut -d' ' -f1)" \
       "$(sha256sum /out/usr/local/bin/firecracker | cut -d' ' -f1)" >/out/usr/local/lib/tqa/firecracker.json

FROM debian:trixie-slim@sha256:62bd423aeee912639ca8ee681c2b762cb3e25137e0a92b20be455898a9f034ad AS vmm
# A signed immutable snapshot pins transitive distribution versions; apt verifies the signed release and every package
# hash, so plain HTTP is safe here, and the slim base has no CA certificates for HTTPS.
RUN printf '%s\n' \
    'deb [check-valid-until=no] http://snapshot.debian.org/archive/debian/20261020T000000Z/ trixie main' \
    'deb [check-valid-until=no] http://snapshot.debian.org/archive/debian-security/20261020T000000Z/ trixie-security main' \
    > /etc/apt/sources.list \
    && rm /etc/apt/sources.list.d/debian.sources \
    && apt-get -o APT::Update::Error-Mode=any -o Acquire::Retries=3 -o Acquire::https::Timeout=30 update \
    && apt-get -o Acquire::Retries=3 -o Acquire::https::Timeout=30 install -y --no-install-recommends \
       e2fsprogs iproute2 nftables \
    && rm -rf /var/lib/apt/lists/*
COPY --from=firecracker /out/ /
# The rootfs pipeline runs in this image, so its identity pins the guest init and the build script (SBX-F-010).
COPY --from=vm-init-build /build/target/release/tqa-vm-init /usr/local/lib/tqa/tqa-vm-init
COPY --chmod=0755 images/rootfs/mkrootfs.sh /usr/local/lib/tqa/mkrootfs.sh
COPY --chmod=0755 images/vmm/launch.sh /usr/local/lib/tqa/launch
LABEL org.opencontainers.image.title="TensorQuay Agent VM host" \
      org.opencontainers.image.description="Firecracker and its per-VM network and storage tools" \
      org.opencontainers.image.licenses="Apache-2.0"
# What this image's Firecracker offers the gateway (ADR-0006 amendment of 8 Dec 2026): the task's drives on worker
# threads, and PCI unless the kernel command line turns it off. A gateway sends the faster VM configuration only to an
# image with this label, so a gateway and a VM host image from different releases still start VMs.
LABEL org.tensorquay.vmm.block-io="threads"
# The VMM's fixed unprivileged uid (ADR-0006). Setup steps that need the container's namespaced root say so explicitly.
USER 10000:10000
HEALTHCHECK NONE
