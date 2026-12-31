# Linux machine feasibility trials (ADR-0049)

Run [trials.py](trials.py) **only in a disposable VM** without important files or shared host folders. It creates
two temporary Linux users, starts transient system services, mounts a sample directory and deliberately causes a
small allocation to exceed a unit's memory limit. It removes its test fixtures and accounts on normal exit. Discard
the VM afterwards, including after failure. Do not publish raw console logs or account names.

Use systemd as PID 1, unified cgroup v2, ext4 with ACLs, Python 3.11 or newer, Git, `setfacl`, account tools and
util-linux. Keep loopback port 8080 free. Use a trusted, root-owned directory for the scripts. A nonzero exit means
a check failed or could not run. Read the ACL replacement observation even on success: it tests a rejected option.

- **Original trials** (Debian 13): copy `trials.py` and run `sudo python3 -I trials.py --disposable-vm`. This path
  needs [mount](https://man7.org/linux/man-pages/man8/mount.8.html) with `X-mount.idmap` (util-linux 2.39 or newer).
- **Extended trials** (Debian 12 x86-64): copy both `trials.py` and [isolation.py](isolation.py) side by side. Run
  `sudo python3 -I trials.py --disposable-vm --isolation`. This repeats the original controls and limits, adds
  endpoint, file and process views and uses the kernel mount API instead of `X-mount.idmap`. It needs `unshare`, user
  namespaces, a running system bus, the distribution Python and merged library layout, and libc wrappers for
  `open_tree`, `mount_setattr` and `move_mount`. The temporary home and listeners contain only test data.

## Debian 13 observations, 30 December 2026

Two fresh disk snapshots gave the same results. Debian 13 genericcloud, x86-64, kernel `6.12.122+deb13-cloud-amd64`,
systemd `257.13-1~deb13u1`, Git 2.47.3. QEMU 10.0.13 with software emulation, one virtual CPU, 768 MiB RAM, no
network adapter. The guest booted its own kernel and system manager. Workers ran as non-root users.

| Trial | Control | With the proposed facility |
|---|---|---|
| CPU | 0.4 CPU seconds with no quota: no throttling. | 25,000 of 100,000 microseconds: the throttling counter rose. |
| Task count | The worker started four children under the default ceiling of 829 tasks. | At four tasks including the worker, another child was refused and the cgroup recorded the limit. |
| Memory | A child allocated 64 MiB with no unit cap. | At 48 MiB with swap capped at zero, the child was killed and the unit recorded an out-of-memory kill. The neighbouring listener still answered. |
| Existing project | The second user could not edit directly. A temporary ACL permitted in-place edits, but replacing a file by rename **changed its owner**. | With an ID-mapped mount of a fresh fixture, the edit and replacement retained the original UID, GID and mode. A new file had the owner's IDs. The owner edited and staged both working files. Direct edits were denied after unmount. |
| Two active workspaces | Both users read the other sample; only one listener could bind the shared port. | With separate network namespaces and the other sample folder hidden, both reads were denied and both listeners answered on the same port. Each result stayed in its own folder. |

The first VM boot attempts timed out before useful results. The first script run assumed `systemd` was on the
search path; use `systemctl --version` instead. The next control lacked `cpu.max`: enable CPU weight and accounting
on both runs so the counters exist even without a quota. Neither failed run counted as evidence of enforcement.

## Debian 12 observations, 30 December 2026

Two fresh snapshots of Debian 12 genericcloud, x86-64, kernel `6.1.0-59-cloud-amd64`, systemd `252.39-1~deb12u2`,
util-linux 2.38.1, Python 3.11.2, Git 2.39.5, ext4. Same virtual hardware as above. Both extended runs exited 0.
CPU, memory, swap, concurrent listeners and task limits behaved as above (default ceiling 837 tasks here).

| Question | Control | Observation with the proposed boundary |
|---|---|---|
| Which workspace made the request? | Without a private root, A connected to B's live socket. Both sockets deliberately allowed either UID. | Two concurrent system units sent the same byte through their own loopback adapters. One collector outside the units identified A and B by the receiving Unix sockets, checked the sender UIDs independently and answered only after both arrived. Neither unit could find or connect to its peer's socket. |
| Is a port restriction enough (BH-24)? | With the same file allowlist but **without** `PrivateNetwork`, the outside listener received a byte at a second loopback address on the adapter's port. | Both private units got connection refused at that address while their own adapters answered on the same port. No extra request reached the outside listener. |
| What is visible (BH-21, BH-27)? | The ordinary unit read the sample home file and saw the real system bus socket, the service socket and the other project. | Starting from an empty `RootDirectory`, bind only the interpreter, libraries, probe, own socket and writable project. Both units wrote their own result. The home tree, bus, service socket and other sample were absent, not just unreadable. |
| Can an older mount tool preserve ownership? | Direct edits failed; ACL replacement changed the owner again. | With a single UID/GID mapping on a detached clone, `mount_setattr(2)` then `move_mount(2)` worked without the newer mount option. Replacement and edits preserved the original IDs and mode, a new file had the owner's IDs, the owner staged edits and direct writes failed after unmount. |

The first extended run failed a path check. A diagnostic rerun identified the root user's home path: systemd can
create a directory with that name in the new root. The final probe requires a different device/inode pair from the
host's directory and an empty directory in the unit. The control must see the original identity. A missing bus or
failed control is not a pass. The earlier two-workspace test hides one named path; the new test does not use that
rule. The adapters and collector are fixtures, not the production proxy or authenticated machine link.

## Process visibility on Debian 12, 31 December 2026

The earlier private roots had no `/proc`. The extended trial now runs both non-root units twice with
`MountAPIVFS=yes`, keeping the same file and network restrictions. Only the second pair adds `ProtectProc=invisible`.
Two fresh snapshots of the Debian 12 guest above gave these results **per worker**:

| View | Other users' processes listed | Nonempty command lines readable | Read link at `/proc/1/root` |
|---|---:|---:|---|
| Control, first snapshot | 68 | 11 | Permission denied |
| Control, second snapshot | 69 | 11 | Permission denied |
| Protected, both snapshots | 0 | 0 | No such entry |

Counts vary with the guest. Both control counts must be positive. The probe reads at most one byte per command
line and prints only counts and the link result. In both views it checks its own PID and reads `self/cmdline`,
`meminfo`, `cpuinfo` and `loadavg` under `/proc`. A missing `/proc` or a permission error instead of a hidden root
link is not a pass for the protected pair.

Before adding `ProtectProc=invisible`, both workers failed with `other processes not hidden` (exit 1). The first
attempt also left the collector waiting until timeout, so the workers now finish the endpoint exchange before the
process check. With the setting, the full extended trial exited 0 on both snapshots, including the earlier controls.

## Limits of the evidence

These are bounded trials, not a security suite. They did not exercise a real agent, gateway policy, remote link,
privilege separation of the launcher, mixed-owner projects, arbitrary file modes, NFS, Ubuntu or ARM. Success on
Debian 12 is evidence for this combination, not a claim about every filesystem or older kernel.
No BH case is closed. See [ADR-0049](../../docs/adr/ADR-0049-bare-host.md) for the proposed design.
