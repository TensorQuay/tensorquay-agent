#!/usr/bin/env python3
"""Disposable VM trials for ADR-0049. No gateway or agent, no network outside loopback."""

import contextlib
import errno
import json
import os
from pathlib import Path
import secrets
import selectors
import shutil
import signal
import socket
import subprocess as sp
import sys
import tempfile
import time


def require(ok, message):
    if not ok:
        raise RuntimeError(message)


def run(*cmd):
    return sp.run(cmd, check=True, text=True, stdout=sp.PIPE, timeout=90).stdout.strip()


def count(group, file, key):
    fields = dict(line.split() for line in (group / file).read_text().splitlines())
    return int(fields[key])


def resources():
    # Bound both runs identically: 0.4 CPU seconds, four sleeps, one 64 MiB allocation.
    rel = Path('/proc/self/cgroup').read_text().strip().removeprefix('0::/')
    group = Path('/sys/fs/cgroup') / rel
    cpu = (group / 'cpu.max').read_text().split()
    memory = (group / 'memory.max').read_text().strip()
    swap = (group / 'memory.swap.max').read_text().strip()
    tasks = (group / 'pids.max').read_text().strip()
    before = count(group, 'cpu.stat', 'nr_throttled')
    end = time.process_time() + 0.4
    while time.process_time() < end:
        pass
    throttled = count(group, 'cpu.stat', 'nr_throttled') > before
    refused = False
    with contextlib.ExitStack() as cleanup:
        try:
            for _ in range(4):
                child = sp.Popen(['sleep', '30'])
                cleanup.callback(child.wait, timeout=5)
                cleanup.callback(child.terminate)
        except OSError as exc:
            if exc.errno != errno.EAGAIN:
                raise
            refused = count(group, 'pids.events', 'max') > 0
    # Only accept a failed allocation if the kernel recorded a kill in this unit.
    before = count(group, 'memory.events', 'oom_kill')
    result = sp.run([sys.executable, '-I', '-c', 'bytearray(64 * 1024 * 1024)'], timeout=30)
    killed = count(group, 'memory.events', 'oom_kill') > before
    require(result.returncode == (-signal.SIGKILL if killed else 0), 'unexpected allocator result')
    return dict(cpu=cpu, memory=memory, swap=swap, tasks=tasks, throttled=throttled, refused=refused, killed=killed)


def local_server():
    server = socket.socket()
    server.settimeout(5)
    server.bind(('127.0.0.1', 8080))
    server.listen(1)
    return server


def holds_port(server, marker):
    with socket.create_connection(server.getsockname(), timeout=5) as client:
        conn, _ = server.accept()
        with conn:
            conn.sendall(marker)
        require(client.recv(8) == marker, 'unexpected listener')


def neighbour(base, side):
    here, other = (base / 'a', base / 'b') if side == 'a' else (base / 'b', base / 'a')
    (here / 'result').write_text(side)
    try:
        visible = (other / 'sample').read_text() == 'sample'
    except PermissionError:
        visible = False
    if side == 'a':
        with local_server() as server:
            print(json.dumps({'visible': visible}), flush=True)
            require(sys.stdin.readline() == 'finish\n', 'missing finish request')
            holds_port(server, b'a')
    else:
        try:
            with local_server() as server:
                holds_port(server, b'b')
        except OSError as exc:
            if exc.errno != errno.EADDRINUSE:
                raise
            return dict(visible=visible, bound=False)
    return dict(visible=visible, bound=True)


def worker(base, job):
    require(os.getuid() != 0, 'worker must not run as root')
    if job in ('a', 'b'):
        return neighbour(base, job)
    if job == 'limits':
        return resources()
    project = base / 'project'
    if job.startswith('mapped-'):
        project = base / 'mapped'
        job = job.removeprefix('mapped-')
    if job == 'edit':
        try:
            (project / 'tracked').write_text('agent')
            (project / 'new').write_text('new')
        except PermissionError:
            return False
        return True
    if job == 'replace':
        # An editor may replace a file instead of writing the existing inode.
        replacement = project / 'replacement'
        replacement.write_text('changed')
        replacement.replace(project / 'atomic')
        return True
    if job == 'init':
        (project / 'atomic').write_text('before')
        (project / 'tracked').write_text('original')
        project.chmod(0o770)
        (project / 'tracked').chmod(0o660)
        run('git', 'init', '--quiet', '--template=', str(project))
        run('git', '-C', str(project), 'add', 'tracked')
        return True
    require(job == 'owner', 'unknown job')
    require(run('git', '-C', str(project), 'diff', '--name-only') == 'tracked', 'owner diff')
    (project / 'new').write_text('owner')
    (project / 'tracked').write_text('owner')
    run('git', '-C', str(project), 'add', 'new', 'tracked')
    run('git', '-C', str(project), 'diff', '--exit-code')
    return run('git', '-C', str(project), 'diff', '--cached', '--name-only').splitlines() == ['new', 'tracked']


def unit(base, who, job, props=()):
    args = ['systemd-run', '--quiet', '--wait', '--pipe', '--collect', '--uid=' + who,
            '-p', 'RuntimeMaxSec=120', '-p', 'NoNewPrivileges=yes']
    for prop in props:
        args.extend(['-p', prop])
    return args + [sys.executable, '-I', str(base / 'trials.py'), '--worker', job]


def trial(base, who, job, props=()):
    return json.loads(run(*unit(base, who, job, props)))


def limits(base, who, protected):
    # Have systemd enable all three controllers even on the unbounded unit.
    props = ['CPUWeight=100', 'MemoryAccounting=yes', 'TasksAccounting=yes', 'OOMPolicy=continue']
    if protected:
        props += ['CPUQuota=25%', 'CPUQuotaPeriodSec=100ms', 'TasksMax=4', 'MemoryMax=48M', 'MemorySwapMax=0']
    result = trial(base, who, 'limits', props)
    print('limits', 'protected' if protected else 'control', result, flush=True)
    cpu, period = result['cpu']
    require((int(cpu) * 4 == int(period)) if protected else cpu == 'max', 'CPU quota')
    require(result['memory'] == (str(48 << 20) if protected else 'max'), 'memory limit')
    if protected:
        require(result['swap'] == '0', 'swap limit')
    tasks = result['tasks']
    require(tasks == '4' if protected else (tasks == 'max' or int(tasks) > 5), 'task limit')
    for key in ('throttled', 'refused', 'killed'):
        require(result[key] == protected, key)


def view(base, other, protected):
    if not protected:
        return []
    own = 'a' if other == 'b' else 'b'
    return ['PrivateNetwork=yes', 'PrivateTmp=yes', 'ProtectSystem=strict',
            'ReadWritePaths=' + str(base / own), 'InaccessiblePaths=' + str(base / other)]


def together(base, users, protected):
    first = unit(base, users[0], 'a', view(base, 'b', protected))
    with sp.Popen(first, text=True, stdin=sp.PIPE, stdout=sp.PIPE) as peer:
        try:
            with selectors.DefaultSelector() as ready:
                ready.register(peer.stdout, selectors.EVENT_READ)
                require(ready.select(45), 'first listener did not start')
            a = json.loads(peer.stdout.readline())
            b = trial(base, users[1], 'b', view(base, 'a', protected))
            print('workspaces', 'protected' if protected else 'control', a, b, flush=True)
            require(a['visible'] == b['visible'] == (not protected), 'unexpected sample visibility')
            require(b['bound'] == protected, 'port sharing')
            limits(base, users[1], protected)
            output, _ = peer.communicate('finish\n', timeout=30)
            require(peer.returncode == 0 and json.loads(output)['bound'], 'first listener failed')
        finally:
            if peer.poll() is None:
                peer.kill()
    for side in ('a', 'b'):
        require((base / side / 'result').read_text() == side, 'wrong workspace result')
        (base / side / 'result').unlink()
    print('first listener still works; both results correct', flush=True)


def metadata(path):
    stat = path.stat()
    return stat.st_uid, stat.st_gid, stat.st_mode


def project(base, owner, agent):
    require(trial(base, owner, 'init'), 'project fixture')
    folder = base / 'project'
    tracked = folder / 'tracked'
    original = [metadata(p) for p in (folder, tracked)]
    require(not trial(base, agent, 'edit'), 'unexpected initial write access')
    run('setfacl', '-m', f'u:{agent}:rwx,d:u:{owner}:rwx,d:u:{agent}:rwx', folder)
    run('setfacl', '-m', f'u:{agent}:rw', tracked)
    require(trial(base, agent, 'edit') and tracked.read_text() == 'agent', 'agent edit')
    atomic = folder / 'atomic'
    initial_owner = atomic.stat().st_uid
    require(trial(base, agent, 'replace') and atomic.read_text() == 'changed', 'replace fixture')
    print('atomic replacement preserved owner:', atomic.stat().st_uid == initial_owner, flush=True)
    require(trial(base, owner, 'owner'), 'owner edit and Git')
    require(original == [metadata(p) for p in (folder, tracked)], 'fixture ownership or mode changed')
    run('setfacl', '-b', folder, tracked)
    run('setfacl', '-k', folder)
    require(not trial(base, agent, 'edit'), 'unexpected access after withdrawal')
    require(all((folder / f).read_text() == 'owner' for f in ['tracked', 'new']), 'lost work')
    print('in-place edit: denied, granted, owner edit and Git OK, original UID/GID/mode intact, denied', flush=True)


def mapped_project(base, owner, agent, mount_idmap=None):
    # Try the same edit and replacement on a fresh project with no ACL changes.
    folder = base / 'project'
    folder.rename(base / 'acl-result')
    folder.mkdir()
    shutil.chown(folder, user=owner, group=owner)
    require(trial(base, owner, 'init'), 'mapped fixture')
    require(not trial(base, agent, 'edit'), 'unexpected direct write access')
    target = base / 'mapped'
    target.mkdir()
    uid, gid, _ = metadata(folder)
    mapped_uid, mapped_gid, _ = metadata(base / 'b')
    mapping = f'u:{uid}:{mapped_uid}:1 g:{gid}:{mapped_gid}:1'
    paths = [folder, folder / 'tracked', folder / 'atomic']
    original = [metadata(path) for path in paths]
    if mount_idmap is None:
        run('mount', '--bind', '-o', 'X-mount.idmap=' + mapping, folder, target)
    else:
        mount_idmap(folder, target, uid, gid, mapped_uid, mapped_gid)
    try:
        require(metadata(target)[:2] == (mapped_uid, mapped_gid), 'mapping not active')
        require(trial(base, agent, 'mapped-edit'), 'mapped edit')
        require(trial(base, agent, 'mapped-replace'), 'mapped replacement')
        require((folder / 'atomic').read_text() == 'changed', 'replacement missing')
        require([metadata(path) for path in paths] == original, 'mapped metadata changed')
        require(metadata(folder / 'new')[:2] == (uid, gid), 'new file owner')
        require(trial(base, owner, 'owner'), 'mapped owner edit and Git')
    finally:
        run('umount', target)
    require(not trial(base, agent, 'edit'), 'direct access after unmount')
    print('mapped: in-place and replacement UID/GID/mode intact; new file owner and Git OK', flush=True)


@contextlib.contextmanager
def accounts():
    with contextlib.ExitStack() as cleanup:
        users = ['tqtrial' + secrets.token_hex(5) for _ in range(2)]
        for name in users:
            run('useradd', '--system', '--user-group', '--no-create-home', '--shell', '/usr/sbin/nologin', name)
            cleanup.callback(run, 'userdel', name)
        yield users


def main():
    if len(sys.argv) == 3 and sys.argv[1] == '--worker':
        require(os.getenv('INVOCATION_ID') and Path('/proc/1/comm').read_text().strip() == 'systemd',
                'worker requires systemd')
        print(json.dumps(worker(Path(__file__).parent, sys.argv[2])))
        return
    extra = sys.argv[1:] == ['--disposable-vm', '--isolation']
    require(extra or sys.argv[1:] == ['--disposable-vm'], 'only run in a disposable VM with --disposable-vm')
    require(os.getuid() == 0 and Path('/proc/1/comm').read_text().strip() == 'systemd', 'requires systemd VM')
    require(sp.run(['systemd-detect-virt', '--container', '--quiet'], timeout=5).returncode == 1,
            'refusing a container')
    require(sp.run(['systemd-detect-virt', '--vm', '--quiet'], timeout=5).returncode == 0, 'not a VM')
    require(Path('/sys/fs/cgroup/cgroup.controllers').exists(), 'requires cgroup v2')
    for tool in ['useradd', 'userdel', 'systemd-run', 'git', 'setfacl', 'mount', 'umount']:
        require(shutil.which(tool), 'missing ' + tool)
    release = next(line for line in Path('/etc/os-release').read_text().splitlines() if line.startswith('PRETTY_NAME='))
    print(release, os.uname().machine, os.uname().release, run('systemctl', '--version').splitlines()[0], flush=True)
    with accounts() as users, tempfile.TemporaryDirectory(dir='/var/lib') as root:
        base = Path(root)
        base.chmod(0o755)
        shutil.copyfile(__file__, base / 'trials.py')
        (base / 'trials.py').chmod(0o644)
        for side, user in zip(('a', 'b'), users):
            folder = base / side
            folder.mkdir()
            (folder / 'sample').write_text('sample')
            (folder / 'sample').chmod(0o644)
            folder.chmod(0o755)
            shutil.chown(folder, user=user, group=user)
        (base / 'project').mkdir()
        shutil.chown(base / 'project', user=users[0], group=users[0])
        project(base, *users)
        together(base, users, False)
        together(base, users, True)
        if extra:
            import runpy
            # Load only the companion shipped beside this script, not a module from the working directory.
            companion = Path(__file__).resolve().with_name('isolation.py')
            isolation = runpy.run_path(str(companion))
            isolation['probe'](base, users, companion)
            mapped_project(base, *users, mount_idmap=isolation['mount_idmap'])
        else:
            mapped_project(base, *users)
    print('Completed feasibility trials; review observations separately, not product acceptance')


if __name__ == '__main__':
    main()
