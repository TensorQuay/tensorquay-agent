"""Companion for trials.py --disposable-vm --isolation. Uses only sample projects and local listeners."""

import contextlib
import ctypes
import os
from pathlib import Path
import pwd
import selectors
import shutil
import socket
import struct
import subprocess as sp
import sys
import tempfile


def check(condition, reason):
    if not condition:
        raise RuntimeError(reason)


def mount_idmap(source, target, owner, group, worker, worker_group):
    """Attach a detached copy of the fixture mount. No util-linux ID mapping support needed."""
    libc = ctypes.CDLL(None, use_errno=True)

    def call(name, *args):
        result = getattr(libc, name)(*args)
        if result == -1:
            error = ctypes.get_errno()
            raise OSError(error, f'{name}: {os.strerror(error)}')
        return result

    # Hold a fresh user namespace open while its parent installs exactly one UID and GID mapping.
    wait = 'import sys; print("ready", flush=True); sys.stdin.read(1)'
    with sp.Popen(['unshare', '--user', sys.executable, '-I', '-c', wait],
                  stdin=sp.PIPE, stdout=sp.PIPE) as child, contextlib.ExitStack() as cleanup:
        cleanup.callback(child.stdin.close)
        with selectors.DefaultSelector() as ready:
            ready.register(child.stdout, selectors.EVENT_READ)
            check(ready.select(10) and child.stdout.readline() == b'ready\n', 'no user namespace')
        proc = Path('/proc') / str(child.pid)
        (proc / 'uid_map').write_text(f'{owner} {worker} 1\n')
        (proc / 'setgroups').write_text('deny\n')
        (proc / 'gid_map').write_text(f'{group} {worker_group} 1\n')
        namespace = os.open(proc / 'ns/user', os.O_RDONLY)
        cleanup.callback(os.close, namespace)
        # Linux mount API flags: OPEN_TREE_CLONE, AT_EMPTY_PATH, MOUNT_ATTR_IDMAP, MOVE_MOUNT_F_EMPTY_PATH.
        cwd, clone, empty, idmap, move_empty = -100, 1, 0x1000, 0x100000, 4
        tree = call('open_tree', cwd, os.fsencode(source), clone | os.O_CLOEXEC)
        cleanup.callback(os.close, tree)
        attrs = (ctypes.c_uint64 * 4)(idmap, 0, 0, namespace)
        call('mount_setattr', tree, b'', empty, ctypes.byref(attrs), ctypes.sizeof(attrs))
        call('move_mount', tree, b'', cwd, os.fsencode(target), move_empty)


def listener(stack, address):
    family = socket.AF_INET if isinstance(address, tuple) else socket.AF_UNIX
    sock = stack.enter_context(socket.socket(family))
    sock.settimeout(30)
    sock.bind(address)
    if family == socket.AF_UNIX:
        # The fixture must be reachable without isolation. Lack of Unix permissions is not proof of a hidden path.
        os.chmod(address, 0o666)
    sock.listen(4)
    return sock


def private_request(base, side, proxy):
    # Stand in for the local proxy adapter, inside the unit. Send identical bytes, never a workspace name.
    with contextlib.ExitStack() as stack:
        client = stack.enter_context(socket.create_connection(proxy.getsockname(), timeout=45))
        client.sendall(b'?')
        incoming = stack.enter_context(proxy.accept()[0])
        incoming.settimeout(5)
        relay = stack.enter_context(socket.socket(socket.AF_UNIX))
        relay.settimeout(45)
        relay.connect(str(base / f'{side}.sock'))
        relay.sendall(incoming.recv(1))
        incoming.sendall(relay.recv(1))
        check(client.recv(1) == side.encode(), 'wrong endpoint reply')


def identity(path):
    stat = path.stat()
    return f'{stat.st_dev}:{stat.st_ino}'


def process_view(side, hidden):
    proc = Path('/proc')
    check((proc / 'self').samefile(proc / str(os.getpid())), 'own process missing')
    for name in ('self/cmdline', 'meminfo', 'cpuinfo', 'loadavg'):
        with (proc / name).open('rb', buffering=0) as source:
            check(source.read(1), f'empty {name}')

    # Count only. Never log command lines, process IDs or link targets from the guest.
    seen = readable = 0
    for entry in proc.iterdir():
        if not entry.name.isdecimal():
            continue
        try:
            owner = entry.stat().st_uid
        except FileNotFoundError:
            continue  # A short-lived process can exit during the walk.
        if owner == os.getuid():
            continue
        seen += 1
        try:
            with (entry / 'cmdline').open('rb', buffering=0) as command_line:
                readable += bool(command_line.read(1))
        except (FileNotFoundError, PermissionError):
            continue
    try:
        (proc / '1/root').readlink()
    except FileNotFoundError:
        root = 'absent'
    except PermissionError:
        root = 'denied'
    else:
        raise RuntimeError('read the root link of PID 1')
    print(f'proc {side}: other={seen} nonempty_cmdlines={readable} init_root={root}', flush=True)
    if hidden:
        check(seen == readable == 0 and root == 'absent', 'other processes not hidden')
    else:
        check(seen > 0 and readable > 0 and root == 'denied', 'inconclusive process control')


def worker(base, side, port, home, root_home, hidden):
    check(os.getuid() != 0 and os.getenv('INVOCATION_ID'), 'non-root system unit required')
    control = side == 'control'
    shared_network = side == 'shared-network'
    if shared_network:
        side = 'a'
    other = 'a' if side == 'b' else 'b'
    # systemd can populate a fresh root with an empty /root. Require the pre-created empty
    # directory, never the host's root home, and test that the entire /home path is absent.
    check((identity(Path('/root')) == root_home) == control, 'unexpected root home identity')
    if not control:
        check(not any(Path('/root').iterdir()), 'nonempty root home')
    bus = Path('/run/dbus/system_bus_socket')
    absent = [Path('/home'), home.parent, home, bus,
              base / 'service.sock', base / other / 'sample', base / f'{other}.sock']
    for index, path in enumerate(absent):
        try:
            path.lstat()
        except FileNotFoundError:
            check(not control, 'control path missing')
        else:
            check(control, f'host path unexpectedly visible (probe {index})')
    if control:
        check(home.read_text() == 'sample', 'home control unreadable')
        check(bus.is_socket() and (base / 'service.sock').is_socket(), 'control socket missing')
    with socket.socket(socket.AF_UNIX) as probe:
        probe.settimeout(5)
        try:
            probe.connect(str(base / f'{other}.sock'))
        except FileNotFoundError:
            check(not control, 'control cannot reach peer')
        else:
            check(control, 'reached peer endpoint')
            probe.sendall(b'!')
    with contextlib.ExitStack() as stack:
        proxy = listener(stack, ('127.0.0.1', port))
        try:
            with socket.create_connection(('127.0.0.2', port), timeout=5) as connection:
                check(control or shared_network, 'reached other address on proxy port')
                connection.sendall(b'!')
        except ConnectionRefusedError:
            check(not (control or shared_network), 'same-port control failed')
        if not control and not shared_network:
            check((base / side / 'sample').read_text() == 'sample', 'own project missing')
            (base / side / 'output').write_text(side)
            private_request(base, side, proxy)
            process_view(side, hidden)


def command(base, user, side, port, home, *, hidden=True):
    args = ['systemd-run', '--quiet', '--wait', '--pipe', '--collect', '--uid=' + user,
            '-p', 'RuntimeMaxSec=90', '-p', 'NoNewPrivileges=yes']
    role = side
    if side != 'control':
        root = Path(tempfile.mkdtemp(dir=base))
        if role == 'shared-network':
            side = 'a'
        # Empty root, not a list of things to hide. Match the Debian guest's merged library layout.
        root.chmod(0o755)
        (root / 'root').mkdir(mode=0o755)
        (root / 'root').chmod(0o755)
        check(not (root / 'root').samefile('/root'), 'shared root home')
        (root / 'lib').symlink_to('usr/lib')
        (root / 'lib64').symlink_to('usr/lib64')
        python = Path(sys.executable).resolve()
        library = Path('/usr/lib') / python.name
        inputs = [python, library, Path('/usr/lib64'), Path('/usr/lib/x86_64-linux-gnu'),
                  base / 'isolation.py', base / f'{side}.sock']
        if role != 'shared-network':
            args += ['-p', 'PrivateNetwork=yes']
        if hidden:
            args += ['-p', 'ProtectProc=invisible']
        args += ['-p', f'RootDirectory={root}', '-p', 'MountAPIVFS=yes',
                 '-p', 'BindReadOnlyPaths=' + ' '.join(map(str, inputs)), '-p', f'BindPaths={base / side}']
    return args + [str(Path(sys.executable).resolve()), '-I', str(base / 'isolation.py'),
                   role, str(port), str(home), identity(Path('/root')), 'hidden' if hidden else 'visible']


def receive(stack, sock, marker):
    conn = stack.enter_context(sock.accept()[0])
    conn.settimeout(5)
    check(conn.recv(1) == marker, 'wrong request')
    return conn


def probe(base, users, script):
    with contextlib.ExitStack() as stack:
        home = Path(stack.enter_context(tempfile.TemporaryDirectory(dir='/home')))
        home.chmod(0o755)
        sample = home / 'sample'
        sample.write_text('sample')
        sample.chmod(0o644)
        shutil.copyfile(script, base / 'isolation.py')
        (base / 'isolation.py').chmod(0o644)
        service = listener(stack, str(base / 'service.sock'))
        ports = {side: listener(stack, str(base / f'{side}.sock')) for side in 'ab'}
        other = listener(stack, ('127.0.0.2', 0))
        port = other.getsockname()[1]
        sp.run(command(base, users[0], 'control', port, sample), check=True, timeout=60)
        receive(stack, other, b'!')
        receive(stack, ports['b'], b'!')
        print('control: peer endpoint and other address reached; home, service and bus visible', flush=True)

        # Keep the same allowlisted root as A, changing only network isolation for the same-port control.
        sp.run(command(base, users[0], 'shared-network', port, sample), check=True, timeout=60)
        receive(stack, other, b'!')
        print('shared network only: other address still reached with allowlisted files', flush=True)
        for hidden in (False, True):
            print('process view: ' + ('protected' if hidden else 'control'), flush=True)
            paired_units(base, users, port, sample, ports, hidden)
        with selectors.DefaultSelector() as pending:
            for sock in [service, other, *ports.values()]:
                pending.register(sock, selectors.EVENT_READ)
            check(not pending.select(0), 'unexpected connection')
        print('protected: a via a, b via b; no peer, home, bus, service or other address', flush=True)


def paired_units(base, users, port, sample, ports, hidden):
    with contextlib.ExitStack() as stack:
        workers = []
        for side, user in zip('ab', users):
            args = command(base, user, side, port, sample, hidden=hidden)
            child = stack.enter_context(sp.Popen(args))
            stack.callback(child.kill)
            workers.append(child)
        # One outside collector, two receiving descriptors. Hold both connections open before answering either.
        replies = {}
        for side, user in zip('ab', users):
            conn = receive(stack, ports[side], b'?')
            _, uid, _ = struct.unpack('3i', conn.getsockopt(socket.SOL_SOCKET, socket.SO_PEERCRED, 12))
            check(uid == pwd.getpwnam(user).pw_uid, 'wrong sender for endpoint')
            replies[side] = conn
        for side, conn in replies.items():
            conn.sendall(side.encode())
        for side, child in zip('ab', workers):
            output = base / side / 'output'
            check(child.wait(timeout=30) == 0 and output.read_text() == side, 'unit failed')
            output.unlink()


if __name__ == '__main__':
    check(len(sys.argv) == 6 and sys.argv[1] in ('control', 'shared-network', 'a', 'b')
          and sys.argv[5] in ('visible', 'hidden'), 'run through trials.py')
    worker(Path(__file__).parent, sys.argv[1], int(sys.argv[2]), Path(sys.argv[3]), sys.argv[4],
           sys.argv[5] == 'hidden')
