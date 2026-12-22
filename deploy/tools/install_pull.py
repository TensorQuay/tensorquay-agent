"""The release's images named one by one while deploy/pull-images.sh pulls them (INST-U-056): the pull takes minutes, and
the installer said nothing until its end."""
import re
import subprocess
import tempfile
import threading

import shell

# pull-images.sh's line as each image starts, and the image's name for a person.
STARTS = re.compile(r"^== \S+ pulling \S+/tensorquay-agent-([a-z-]+):")
WORDS = {"runtime": "the Minimal environment", "gateway": "the gateway", "web": "the web app",
         "workstation": "the Workstation environment", "desktop": "the Desktop environment",
         "fake-model": "the test model", "vmm": "the microVM host"}


def namer(command, say):
    """What hears `command`'s lines and says each image as it starts, with its place among the ones asked for."""
    asked = {"--desktop": {"workstation", "desktop"}, "--workstation": {"workstation"}, "--fake-model": {"fake-model"},
             "--microvms": {"vmm"}}
    total = len({"runtime", "gateway", "web"}.union(*(asked.get(flag, set()) for flag in command)))
    started = []

    def said(line):
        image = STARTS.match(line)
        if image:
            started.append(image[1])
            say("Pulling {} ({} of {})…".format(WORDS.get(image[1], image[1]), len(started), total))
    return said


def run_saying(repository, args, *, env=None, timeout=None, said):
    """Runs `args` from `repository` as HostSystem.run does, giving `said` each line of its output as it is printed. Any
    exception, a closed terminal's included, stops the command; past `timeout` it is stopped and named."""
    bound = timeout or 120
    late = threading.Event()
    printed = []
    # A file, not a pipe: nobody reads the errors until the end, and a full pipe would stop the command.
    with tempfile.TemporaryFile("w+", encoding="utf-8", errors="replace") as errors:
        try:
            process = subprocess.Popen(args, cwd=repository, env=env, stdout=subprocess.PIPE, stderr=errors, text=True)
        except OSError as error:
            raise shell.CommandFailed(args, -1, str(error)) from None

        def stop():
            late.set()
            process.kill()
        watch = threading.Timer(bound, stop)
        watch.daemon = True
        watch.start()
        try:
            with process.stdout:
                for line in process.stdout:
                    printed.append(line)
                    said(line.rstrip("\n"))
            process.wait()
        except BaseException:
            process.kill()
            process.wait()
            raise
        finally:
            watch.cancel()
        if late.is_set():
            raise shell.CommandFailed(args, -1, "timed out after {} s".format(bound))
        if process.returncode != 0:
            errors.seek(0)
            raise shell.CommandFailed(args, process.returncode, errors.read())
    return "".join(printed)
