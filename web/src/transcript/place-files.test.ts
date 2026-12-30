import { describe, expect, it } from "vitest";

import { filePath, placeFiles, shownFiles, type Tree } from "./place-files";

const text = (value: string): Tree => ({ type: "text", value });
const el = (
  tagName: string,
  children: Tree[] = [],
  properties: Tree["properties"] = {},
): Tree => ({ type: "element", tagName, properties, children });
const picture = (src: string, alt = "Sales") => el("img", [], { src, alt });
const link = (href: string, words = "Report") =>
  el("a", [text(words)], { href });
const p = (...children: Tree[]) => el("p", children);

/** The tree after the answer's files took their places, in short: a row as its paths, a link as [path], text as it is. */
function placed(blocks: Tree[], writing = false): string[] {
  const tree: Tree = { type: "root", children: blocks };
  placeFiles({ writing })(tree);
  const said = (node: Tree): string => {
    if (node.tagName === "figure")
      return `<${shownFiles(node)
        .map(({ path }) => path)
        .join(" ")}>`;
    const inside = (node.children ?? []).map(said).join("");
    if (node.tagName === "button")
      return `[${String(node.properties?.dataFile)}]`;
    if (node.tagName === "img") return `(${String(node.properties?.src)})`;
    if (node.tagName === "a") return `{${String(node.properties?.href)}}`;
    return node.type === "text" ? (node.value ?? "") : inside;
  };
  return (tree.children ?? []).map(said).filter((line) => line.trim());
}

// WEB-U-760: which address in an answer is a file of the task's workspace. Everything else stays as it was.
describe("WEB-U-760 a file's address in an answer", () => {
  it.each([
    ["chart.png", "chart.png"],
    ["./out/chart.png", "out/chart.png"],
    ["/workspace/out/chart.png", "out/chart.png"],
    ["file:///workspace/out/chart.png", "out/chart.png"],
    ["sandbox:/workspace/chart.png", "chart.png"],
    ["sandbox:chart.png", "chart.png"],
    ["my%20chart.png", "my chart.png"],
    ["%E5%9B%BE.png", "图.png"],
    ["notes#2.md", "notes#2.md"],
    ["Chart.PNG", "Chart.PNG"],
    ["out/../chart.png", "chart.png"],
    // Coding agents name a line in the file; the file is what opens.
    ["src/app.ts:42", "src/app.ts"],
    ["app.ts:42", "app.ts"],
    ["src/app.ts:42:7", "src/app.ts"],
    ["src/app.ts:42-60", "src/app.ts"],
    ["src/app.ts#L42", "src/app.ts"],
    ["src/app.ts#L42-L60", "src/app.ts"],
    ["src/app.ts#L42C3-L60C1", "src/app.ts"],
    ["/workspace/src/app.ts:42", "src/app.ts"],
    ["src/Makefile:3", "src/Makefile"],
    ["src/app.ts#Later", "src/app.ts#Later"],
  ])("reads %s as %s", (address, path) => {
    expect(filePath(address)).toBe(path);
  });

  it.each([
    "https://example.com/pixel.png",
    "HTTP://example.com/pixel.png",
    "%68ttps://example.com/pixel.png",
    "//host/x.png",
    "sandbox://host/x.png",
    "file://host/x.png",
    "data:image/png;base64,AAAA",
    "blob:https://example.com/1",
    "javascript:alert(1)",
    "java\nscript:alert(1)",
    "mailto:ana@example.com",
    "tel:12345678",
    "localhost:3000",
    "https://example.com:8080",
    "https://example.com/app.ts:42",
    "https://example.com/app.ts#L42",
    "/etc/passwd:3",
    "/c/0195d8c0-0000-7000-8000-000000000001",
    "/api/v1/conversations",
    "/etc/passwd",
    "../../etc/passwd",
    "%2e%2e/secret.txt",
    "out/../../secret.txt",
    "#part",
    "?q=1",
    "out/",
    "%",
    "",
    `data:image/png;base64,${"A/1:".repeat(250_000)}`,
  ])("leaves %.40s alone", (address) => {
    expect(filePath(address)).toBeNull();
  });
});

// WEB-U-761: where a file stands in the answer.
describe("WEB-U-761 the places of an answer's files", () => {
  it("shows a file alone on its line, a picture or not, whichever way it was written", () => {
    expect(placed([p(picture("chart.png"))])).toEqual(["<chart.png>"]);
    expect(placed([p(link("chart.png"))])).toEqual(["<chart.png>"]);
    expect(placed([p(link("report.pdf"))])).toEqual(["<report.pdf>"]);
  });

  it("puts several files side by side, also from lines and lists of their own", () => {
    expect(
      placed([p(picture("a.png"), text("\n"), picture("b.png"), el("br"))]),
    ).toEqual(["<a.png b.png>"]);
    expect(
      placed([p(picture("a.png")), text("\n"), p(picture("b.png"))]),
    ).toEqual(["<a.png b.png>"]);
    expect(
      placed([
        el("ul", [
          text("\n"),
          el("li", [link("report.pdf")]),
          el("li", [text("\n"), p(link("budget.xlsx")), text("\n")]),
        ]),
      ]),
    ).toEqual(["<report.pdf budget.xlsx>"]);
  });

  it("keeps a sentence whole and puts its picture under it; another file stays a link", () => {
    expect(
      placed([
        p(text("Here it is: "), picture("chart.png"), text(" as asked.")),
        p(text("Page 1 of "), link("report.pdf"), text(" is enough.")),
      ]),
    ).toEqual([
      "Here it is: [chart.png] as asked.",
      "<chart.png>",
      "Page 1 of [report.pdf] is enough.",
    ]);
  });

  it("makes links in a table, and leaves code alone", () => {
    expect(
      placed([
        el("table", [el("tr", [el("td", [picture("chart.png")])])]),
        el("pre", [el("code", [text("![x](chart.png)")])]),
      ]),
    ).toEqual(["[chart.png]", "![x](chart.png)"]);
  });

  it("shows the same file once; the second time it is a link", () => {
    expect(
      placed([
        p(picture("chart.png")),
        p(text("Again:")),
        p(picture("./chart.png")),
      ]),
    ).toEqual(["<chart.png>", "Again:", "[chart.png]"]);
  });

  it("leaves addresses that are no files as they were (WEB-U-760)", () => {
    expect(
      placed([
        p(picture("https://example.com/pixel.png")),
        p(link("https://example.com")),
        p(picture("../../etc/passwd")),
      ]),
    ).toEqual([
      "(https://example.com/pixel.png)",
      "{https://example.com}",
      "(../../etc/passwd)",
    ]);
  });

  it("shows nothing from the block that is still being written, only from finished ones", () => {
    const blocks = () => [p(picture("a.png")), p(text("And "), link("b.png"))];
    expect(placed(blocks(), true)).toEqual(["<a.png>", "And [b.png]"]);
    expect(placed([p(picture("a.png"))], true)).toEqual(["[a.png]"]);
    expect(placed(blocks())).toEqual(["<a.png>", "And [b.png]", "<b.png>"]);
  });

  it("carries the words for a picture, or the file's name", () => {
    const tree: Tree = {
      type: "root",
      children: [
        p(picture("out/a.png", "Sales by month"), picture("b.png", "")),
      ],
    };
    placeFiles({ writing: false })(tree);
    expect(shownFiles(tree.children?.[0])).toEqual([
      { path: "out/a.png", words: "Sales by month" },
      { path: "b.png", words: "b.png" },
    ]);
  });

  // WEB-U-804: the page treats a missing file by how it was written.
  it("says of a link that it was one, on a line and in a list, and nothing of a picture", () => {
    const tree: Tree = {
      type: "root",
      children: [
        p(link("example.com", "example.com"), picture("a.png")),
        el("ul", [el("li", [link("report.pdf")])]),
      ],
    };
    placeFiles({ writing: false })(tree);
    expect(shownFiles(tree.children?.[0])).toEqual([
      { path: "example.com", words: "example.com", link: true },
      { path: "a.png", words: "Sales" },
      { path: "report.pdf", words: "Report", link: true },
    ]);
  });
});
