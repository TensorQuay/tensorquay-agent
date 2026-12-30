"""The untrusted-content marker as the runtime writes it around a server's text (SEC-034, SEC-040), for the stack
tests: `unmarked` checks that a result is exactly one block and returns its text. The block's id is the runtime's own
and can't be computed here (random bytes go into it), so what counts is its form and that the closing tag repeats it."""
import re


def _escape(value):
    for raw, escaped in (("&", "&amp;"), ('"', "&quot;"), ("<", "&lt;"), (">", "&gt;"), ("\n", "&#10;"), ("\r", "&#13;")):
        value = value.replace(raw, escaped)
    return value


def unmarked(content, server, tool):
    """The text inside `content`, which must be exactly one block from `server` and `tool`."""
    opening = re.escape(f'<untrusted-content source="mcp" server="{_escape(server)}" tool="{_escape(tool)}"')
    block = re.fullmatch(rf'{opening} id="([0-9a-f]{{16}})">\n(.*)\n</untrusted-content id="\1">', content, re.DOTALL)
    if not block or "untrusted-content" in block[2]:
        raise AssertionError(f"not one untrusted-content block from mcp.{server}.{tool}: {content!r}")
    return block[2]
