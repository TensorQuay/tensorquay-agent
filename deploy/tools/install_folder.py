"""The folder an installation goes into: the words that refuse one the installer can't use, before any question,
download or file (INST-U-017)."""
import errno
import os
from pathlib import Path
import re

DEFAULT_PORT = 8080
CHOOSE = "The installer makes its own folder: choose another with --install-dir."


def unusable(folder):
    """Why no installation can be in `folder` or be made there (a file in its place or above it, a place closed to
    this account), or None. Only the nearest folder that exists is asked."""
    for place in (folder, *folder.parents):
        try:
            place.lstat()
        except (FileNotFoundError, NotADirectoryError):
            continue
        except PermissionError:
            return "This account can't look into {}. {}".format(place.parent, CHOOSE)
        except OSError as error:
            if error.errno == errno.ELOOP:
                continue  # below a link that leads to itself, which is found next
            raise
        if not os.path.isdir(place):
            return "{} is {}. {}".format(
                place, "a link that leads to no folder" if place.is_symlink() else "a file, not a folder", CHOOSE)
        needed = os.X_OK if place == folder else os.W_OK | os.X_OK
        if not os.access(place, needed):
            return "This account can't {} {}. {}".format(
                "look into" if place == folder else "make a folder in", place, CHOOSE)
        return None
    return None


def taken(folder, compose_env, down):
    """The words for a folder that is there already, or None. `down` is the line that stops its installation."""
    if compose_env.exists():
        settings = compose_env.read_text()
        if not re.search(r"^TQA_[A-Z_]+=.", settings, re.M):
            # An empty file isn't a server: no address, no upgrade and no backup to speak of.
            return ("{} is there, but it holds none of an installation's settings, so it isn't a working one's. "
                    "Nothing was changed. Look at what the folder holds, or choose another with --install-dir.".format(
                        compose_env))
        port = re.search(r"^TQA_HTTP_PORT=(\d+)$", settings, re.M)
        return ("There is already an installation in {}, at http://localhost:{}. The installer never changes one. To "
                "upgrade it, follow \"Upgrading to a new release\" in deploy/README.md: a backup, "
                "deploy/pull-images.sh for the new release, then the same up line. To remove the stack and keep its "
                "files: {}".format(folder, port[1] if port else DEFAULT_PORT, down))
    if folder.exists():
        return "{} is already there{}. {}".format(
            folder, " and isn't empty" if any(folder.iterdir()) else " (empty)", CHOOSE)
    return None
