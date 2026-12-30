# Linux machine feasibility trials (ADR-0049)

Run [trials.py](trials.py) **only in a disposable VM** without important files or shared host folders. It creates
two temporary Linux users, starts transient system services, mounts a sample directory and deliberately causes a
small allocation to exceed a unit's memory limit. It removes its test fixtures and accounts on normal exit. Discard
the VM afterwards, including after failure. Do not publish raw console logs or account names.

Use systemd as PID 1, unified cgroup v2, ext4 with ACLs, Python 3.11 or newer, Git, `setfacl`, account tools and
[util-linux mount](https://man7.org/linux/man-pages/man8/mount.8.html) with `X-mount.idmap`. Keep loopback port
8080 free. Copy the script into the guest and run `sudo python3 -I trials.py --disposable-vm`. A nonzero exit means
a check failed or could not run. Read the ACL replacement observation even on success: it tests a rejected option.

## Observations, 30 December 2026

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

These are bounded trials, not a security suite. They did not exercise a real agent, gateway policy, remote link,
privilege separation of the launcher, mixed-owner projects, arbitrary file modes, other kernels or distributions.
No BH case is closed. See [ADR-0049](../../docs/adr/ADR-0049-bare-host.md) for the proposed design.
