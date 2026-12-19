"""The mark an unfinished installation keeps (.install-unfinished, 0600 in the installation's 0700 folder): the answers
its first run was given, so the rerun the installer prints finishes it (INST-U-002). Since 18.6.0 it also keeps the
first administrator as given: the email, and the password file's full path when it is a regular file, never the
password (INST-U-008)."""
import json
from pathlib import Path
import stat

UNFINISHED = ".install-unfinished"
KEYS = {"origin", "port", "https", "fake", "name"}


def password_path(given):
    """The full path of a password file worth keeping, or None: a pipe (--admin-password-file <(pass show x)) can't
    be read again by a rerun, which then asks for the password."""
    if not given:
        return None
    path = Path(given).expanduser()
    try:
        return str(path.resolve()) if stat.S_ISREG(path.stat().st_mode) else None
    except OSError:
        return None


def write(path, address, fake, name, email, password_file):
    path.write_text(json.dumps({
        "origin": address.origin, "port": address.port, "https": address.https, "fake": fake, "name": name,
        "admin_email": email, "admin_password_file": password_path(password_file)}) + "\n")
    path.chmod(0o600)


def read(path, compose_env):
    """The answers of an installation this installer started and didn't finish, or None. One made by hand, or one
    this installer finished, has no such file: it is never touched."""
    if not (path.is_file() and compose_env.is_file()):
        return None
    try:
        state = json.loads(path.read_text())
    except (OSError, ValueError):
        return None
    return state if isinstance(state, dict) and KEYS <= state.keys() else None


def take(args, state):
    """Puts the kept administrator into `args` where this run gives none (a mark an 18.5 installer wrote has
    neither: the rerun asks as it did). Returns the line that names every kept answer, or None, and whether the
    password file came from the mark."""
    email, password_file = state.get("admin_email"), state.get("admin_password_file")
    kept_email = args.admin_email is None and bool(email)
    kept_file = args.admin_password_file is None and bool(password_file)
    if kept_email:
        args.admin_email = email
    if kept_file:
        args.admin_password_file = password_file
    if kept_email and kept_file:
        kept = "the administrator {}, with the password in {}.".format(email, password_file)
    elif kept_email and args.admin_password_file is None:
        # Under --yes nothing is asked: the rerun stops and names the option (YES_ADMINISTRATOR).
        kept = "the administrator {}; the password isn't kept{}.".format(
            email, "" if args.yes else ", so it is asked again")
    elif kept_email:
        kept = "the administrator {}.".format(email)
    elif kept_file:
        kept = "the password in {}.".format(password_file)
    else:
        return None, False
    return "Kept from the first run: " + kept, kept_file
