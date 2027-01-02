import { describe, expect, it } from "vitest";

import type { ToolView } from "../transcript/types";

import { justRead, listed } from "./just-read";

const tool = (
  name: string,
  given: unknown,
  status: ToolView["status"] = "ok",
): ToolView => ({
  id: `call-${name}`,
  name,
  arguments: given,
  status,
  output: "",
  result: "done",
  ran: true,
  startedAt: null,
  durationMs: null,
  exitCode: null,
});
const page = (url: unknown) => tool("fetch_url", { url });
const refused = (...lastCalls: ToolView[]) => ({
  failure: "refused" as const,
  lastCalls,
});
const names = (...calls: ToolView[]) => justRead([refused(...calls)]).names;

// WEB-U-739: what a refused request had just brought in is named on the page and in the line to the agent. A page's address
// can hold what nobody should read there: a query with a token, or a name and a password.
describe("WEB-U-739 what was just read", () => {
  it.each([
    ["https://example.invalid/a/b", "https://example.invalid/a/b"],
    [
      "https://ana:s3cret@example.invalid:8443/a?token=t#part",
      "https://example.invalid:8443/a",
    ],
    // No address a browser could open: the same three go, whatever stands around them.
    ["example.invalid/a?token=t", "example.invalid/a"],
    ["example.invalid/a#part\nmore", "example.invalid/a"],
    ["http://ana:s3cret@exa mple/a?token=t", "http://exa mple/a"],
  ])("names %s without its secrets", (url, shown) => {
    expect(names(page(url))).toEqual([shown]);
  });

  it("names each file and page once, ten at most, and only of refused turns", () => {
    const read = (path: string) => tool("read_file", { path });
    const many = Array.from({ length: 12 }, (_, at) => read(`f${at}.txt`));
    expect(names(read("a.txt"), read("a.txt"))).toEqual(["a.txt"]);
    expect(names(...many)).toHaveLength(10);
    expect(
      justRead([
        { failure: "passing", lastCalls: [read("other.txt")] },
        refused(read("a.txt")),
      ]).names,
    ).toEqual(["a.txt"]);
  });

  it("leaves out a call that failed, one of another tool, and one without a name", () => {
    expect(
      names(
        tool("read_file", { path: "gone.txt" }, "error"),
        tool("write_file", { path: "written.txt" }),
        page(undefined),
        tool("read_file", null),
      ),
    ).toEqual([]);
  });

  it("says of a command only that there was one, last in the list", () => {
    const read = justRead([
      refused(
        tool("shell", { command: "echo the very words" }),
        tool("read_file", { path: "a.txt" }),
      ),
    ]);
    expect(read).toEqual({ names: ["a.txt"], command: true });
    expect(listed(read, "a command’s output")).toBe(
      "a.txt, a command’s output",
    );
    expect(listed(justRead([refused()]), "a command’s output")).toBe("");
  });
});
