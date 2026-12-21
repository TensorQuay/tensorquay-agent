"""The installer's questions about the model server: its address as the gateway's container reaches it, the model's
name and context, and the options that only a model server has."""
import ipaddress
import re
import urllib.parse

from shell import Refused

DEFAULT_CONTEXT = 32768
OLLAMA_LISTEN = ("Ollama listens on 127.0.0.1 only unless it is started with OLLAMA_HOST=0.0.0.0:11434, which also "
                 "opens it to your network")


def check_model_url(text):
    text = text.strip()
    parts = urllib.parse.urlsplit(text)
    if parts.scheme not in ("http", "https") or not parts.hostname or re.search(r"\s", text):
        raise Refused("Give the server's chat-completions address with http:// or https://, such as "
                      "https://models.example/v1 or http://host.docker.internal:8000/v1.")
    return text


def loopback(url):
    """A loopback address: from the gateway's container it names the container itself, never this computer."""
    host = (urllib.parse.urlsplit(url).hostname or "").rstrip(".").lower()
    if host == "localhost" or host.endswith(".localhost"):
        return True
    try:
        address = ipaddress.ip_address(host)
    except ValueError:
        return False
    return address.is_loopback or address.is_unspecified


def check_reachable_url(text, platform, network_address):
    """check_model_url, refusing a loopback address with the address that reaches this computer instead: the gateway
    calls the model server from its own container, where localhost is the container (the newcomer's first answer for
    a server on this computer, such as Ollama's http://localhost:11434/v1)."""
    url = check_model_url(text)
    if not loopback(url):
        return url
    parts = urllib.parse.urlsplit(url)
    rest = (":{}".format(parts.port) if parts.port else "") + parts.path
    lead = "Here {} would be the gateway's own container, not this computer.".format(parts.hostname)
    if platform == "darwin":
        raise Refused(lead + " With Docker Desktop, this computer is host.docker.internal: {}://host.docker.internal{}"
                      .format(parts.scheme, rest))
    where = ("{}://{}{}".format(parts.scheme, network_address, rest) if network_address else
             "its address on your network, with the same port (hostname -I shows it)")
    raise Refused(lead + " Use this computer's network address instead: {}. The model server must listen on that "
                         "address: {}.".format(where, OLLAMA_LISTEN))


def is_local(url):
    """A server on this computer or the owner's network, as the gateway tells it (a local route's check)."""
    host = (urllib.parse.urlsplit(url).hostname or "").rstrip(".").lower()
    if host in ("localhost", "host.docker.internal") or host.endswith((".localhost", ".local", ".internal")):
        return True
    try:
        return not ipaddress.ip_address(host).is_global
    except ValueError:
        return "." not in host


def check_model_name(text):
    text = text.strip()
    if not text or "\n" in text or "\r" in text or len(text) > 200:
        raise Refused("Give the model's name as the server knows it, on one line.")
    return text


def check_context(text):
    text = text.strip()
    if not text:
        return DEFAULT_CONTEXT
    if not text.isdigit() or not 1024 <= int(text) <= 10_000_000:
        raise Refused("Give the model's context in tokens as the server sets it, such as 32768.")
    return int(text)


def server_options(args):
    """The options given that only a model server has, without its address (INST-U-018)."""
    return [option for option, value in (("--model", args.model), ("--key-file", args.key_file),
                                         ("--context", args.context)) if value is not None]
