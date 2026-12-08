# Firecracker build

The VM host image builds Firecracker from the source of its release tag. It applies one patch,
`firecracker-block-threads.patch`, instead of using the published binary (ADR-0006, amendment of 8 Dec 2026).
`images/vmm/Dockerfile` pins:
- the version (`FIRECRACKER_VERSION`);
- the source archive's SHA-256 (`FIRECRACKER_SOURCE_SHA256`; the archive's tree is the tag's tree);
- the toolchain Firecracker's `rust-toolchain.toml` names (1.97.0), since a standard library change can make a system
  call its seccomp filters do not allow.

GitHub generates tag archives. If it ever changes how, the build stops at the checksum: compare the new archive's tree
with the tag (`git archive v1.17.0`) before pinning it again.

The build applies the patch with no fuzz and runs `cargo build --locked`: Firecracker's `Cargo.lock` pins every crate
by checksum, and its one git dependency (`micro_http`) by commit. The image carries
`/usr/local/lib/tqa/firecracker.json` with the version, the source and patch SHA-256 and the binary's SHA-256.
Firecracker's `LICENSE`, `NOTICE` and `THIRD-PARTY` files, the patch and this file are in
`/usr/share/doc/firecracker`.

## Why

PERF-012 holds a microVM's disk work to at least 70 % of the same work on the host. It measures sequential write,
sequential read, random write and random read. Stock Firecracker fails it, mostly on writes:

| Stock setup | Why it fails |
|---|---|
| `Sync` engine (the default) | Handles one request at a time, through the host page cache. The guest's write-back is serialised, and every byte is copied twice before it reaches the disk. |
| `Async` engine | Uses io_uring, which is a developer preview in v1.17.0. Docker's default seccomp profile does not allow io_uring, and it is a frequent target of kernel exploits. Running it meant weakening the VMM's confinement, and microVMs exist for isolation. |

With the patch, PERF-012 passed all 18 runs on 8 Dec 2026, at one and two vCPUs. This was with the default four
workers, PCI and the guest's write-back settings (see ADR-0006):
- random read 0.75–0.87;
- random write 0.73–1.08;
- sequential write 1.22–1.73;
- sequential read 0.94–1.07.

This ran with Docker's default profile and no io_uring anywhere.

## What the patch changes

1. **The `Async` engine runs on worker threads.**
   - It uses `TQA_FC_BLOCK_THREADS` threads per drive (default 4, 1 to 64), which call `preadv`, `pwritev` and `fsync`.
   - A read that arrives alone, the only request staged with none in flight, runs at once on the VMM thread, as with
     the `Sync` engine. One-at-a-time reads pay no hand-off.
   - Flushes are not ordered against writes in flight, as with io_uring. The guest waits for the writes a flush covers
     before it sends the flush.
2. **Writable `Async` drives skip the host page cache.**
   - They open with `O_DIRECT` when a 512-byte direct read at a 512-byte (not page) aligned address works. The
     guest's sectors are 512 bytes.
   - Otherwise, or when the direct open itself fails, they open as before and say so in the log.
   - Read-only drives and `Sync` drives are unchanged.
3. **No seccomp filter allows io_uring.**
   - `io_uring_setup`, `io_uring_enter` and `io_uring_register` leave the vmm filter, and `io_uring_enter` leaves the
     vcpu filter.
   - The vmm filter gains `preadv` and `pwritev`, the positioned forms of the reads and writes it already allows.
4. **The workers run under the vmm filter.**
   - They are created while the drives are built, before any filter applies; thread creation is not in the filter.
   - Each then waits until `main` gives it the vmm filter. It installs that filter on itself, before the vmm thread
     installs its own and before the event loop hands it any request. If one cannot, Firecracker stops.
   - Both start paths do this: `--no-api`, which our launch uses, and the API server.
   - An engine asked for on a thread that is filtered already (a drive added after boot) is refused, not left
     unfiltered.
   - Draining (snapshot, reset, drop) runs no I/O on the calling thread. A guest's device reset drains from a vCPU
     thread, whose filter allows no file reads or writes.

**Limits** (we use none of these):
- an `Async` drive cannot have its file swapped (drive patch);
- `Async` drives take no discard, as upstream;
- a drive added after boot cannot use `Async`.

## The image label

The VM host image carries `org.tensorquay.vmm.block-io=threads`. A gateway sends the task's drives `io_engine: "Async"`
and boots without `pci=off` only to an image with this label; to an older image it sends the `Sync` engine and
`pci=off`, as before. The launcher enables PCI unless the kernel command line turns it off. So a gateway and a VM host
image from different releases still start VMs (SBX-F-041), at the old speed until both are this release's.

## Moving to a new Firecracker release

1. Apply the patch to the new tag with `git am` and resolve any conflicts. Regenerate it with
   `git format-patch -1 --stdout --zero-commit`.
2. Run Firecracker's unit tests of the block device and seccomp modules one at a time, as upstream does
   (`cargo test -p vmm --lib -- --test-threads=1 devices::virtio::block seccomp`). Run them outside Docker's seccomp
   profile, since a seccomp test reads its own thread's level. Then run clippy with Firecracker's workspace lints and
   `cargo fmt --check`.
3. Update `FIRECRACKER_VERSION`, `FIRECRACKER_SOURCE_SHA256` and the Rust image to the new `rust-toolchain.toml`.
4. Run PERF-012, the KVM gate and the microVM end-to-end tests on the new VM host image.

Before dropping the patch, check that upstream's own engines pass PERF-012 under Docker's default seccomp profile.

## Licence

Firecracker is Apache-2.0, and so is the patch. Each file it changes carries a notice saying so. The new file
(`io/thread_io.rs`) carries its own copyright line.
