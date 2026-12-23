"""Watches the Desktop's VNC server (SBX-U-030). x11vnc can hang instead of ending: alive, listening and silent. desktop-init
starts it again only when it ends, so a person's screen stayed frozen. Every 15 s this makes a viewer's greeting to it, up to
the server's own description of the screen, and asks for no picture. One left unanswered may be a busy moment; after the
second in a row the server is ended with KILL, as a TERM is what it can hang on. Loopback only; it reads nothing else."""
import os
import signal
import socket
import struct
import sys
import time

PORT, EVERY, PATIENCE = 5900, 15, 5


def exact(connection, count):
    data = b""
    while len(data) < count:
        chunk = connection.recv(count - len(data))
        if not chunk:
            raise EOFError("closed")
        data += chunk
    return data


def answers(port, patience):
    """Whether the server greets a viewer; None when nothing listens, or it closed: it is being started again."""
    try:
        with socket.create_connection(("127.0.0.1", port), timeout=patience) as connection:
            exact(connection, 12)
            connection.sendall(b"RFB 003.008\n")
            exact(connection, exact(connection, 1)[0])
            connection.sendall(b"\x01")
            exact(connection, 4)
            connection.sendall(b"\x01")
            exact(connection, struct.unpack(">I", exact(connection, 24)[20:])[0])
            return True
    except TimeoutError:
        return False
    except (OSError, EOFError):
        return None


def end_the_server():
    """KILL to every x11vnc of this sandbox's own user."""
    for entry in os.listdir("/proc"):
        try:
            with open("/proc/{}/comm".format(entry), encoding="ascii") as name:
                if entry.isdigit() and name.read().strip() == "x11vnc":
                    os.kill(int(entry), signal.SIGKILL)
        except (OSError, ValueError):
            continue


def watch(port=PORT, wait=time.sleep, kill=end_the_server, patience=PATIENCE):
    silent = False
    while True:
        wait(EVERY)
        answered = answers(port, patience)
        if answered is not False:
            silent = False
        elif silent:
            print("tqa-desktop-init: the VNC server hangs; ending it", file=sys.stderr, flush=True)
            kill()
            silent = False
        else:
            silent = True


if __name__ == "__main__":
    watch()
