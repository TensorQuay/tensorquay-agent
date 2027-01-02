import { extension, IMAGE_TYPES } from "../files/file-kind";
import { workspacePath } from "../files/workspace-path";

/**
 * A file the agent names in its answer: its workspace path, the agent's words for it (its name without any), and whether it
 * was written as a link: a model also writes a site's name as one, `[example.com](example.com)` (WEB-U-804).
 */
export type ShownFile = { path: string; words: string; link?: true };

/** An element or a text of the answer's tree, as far as this module reads it. */
export type Tree = {
  type: string;
  tagName?: string;
  value?: string;
  properties?: Record<string, unknown> | undefined;
  children?: Tree[];
};

export const fileNameOf = (path: string) =>
  path.slice(path.lastIndexOf("/") + 1);
export const isPicture = (path: string) => extension(path) in IMAGE_TYPES;

/** An address that names its own place: a scheme, another host, a part of this page. */
const ELSEWHERE = /^(?:[a-z][a-z\d+.-]*:|\/\/|[#?])/i;

/** A place in the file, as coding agents write it: `#L42`, `#L42-L60`, `:42`, `:42:7`, `:42-60`. */
const LINES = /#L\d+(?:C\d+)?(?:-L?\d+(?:C\d+)?)?$/i;
const COLONS = /:\d+(?::\d+)?(?:-\d+)?$/;

/**
 * The workspace file an address in an answer names (WEB-U-760), or null: then it stays what it was. Percent signs are
 * read once and before anything is decided, so a written-out scheme or `..` hides nothing. The result is only ever sent
 * as a file's name to the task's own file routes, never used as an address. A line it names is left off: the file opens.
 * `:42` counts as one only after a folder or an ending, or `localhost:3000` would be a file.
 */
export function filePath(address: string): string | null {
  let path: string;
  try {
    path = decodeURIComponent(address);
  } catch {
    return null;
  }
  path = path.replace(/^(?:file:\/\/(?=\/)|sandbox:)/i, "");
  if ([...path].some((sign) => sign < " ")) return null;
  path = path.replace(LINES, "");
  const file = path.replace(COLONS, "");
  if (/[./]/.test(file)) path = file;
  if (ELSEWHERE.test(path) || path.endsWith("/")) return null;
  return workspacePath(path);
}

const wordsIn = (node: Tree): string =>
  node.type === "text"
    ? (node.value ?? "")
    : (node.children ?? []).map(wordsIn).join("");

/** The file a picture or a link names, or null. */
function fileOf(node: Tree): ShownFile | null {
  const picture = node.tagName === "img";
  if (!picture && node.tagName !== "a") return null;
  const address = node.properties?.[picture ? "src" : "href"];
  const path = typeof address === "string" ? filePath(address) : null;
  if (path === null) return null;
  const words = picture ? node.properties?.alt : wordsIn(node);
  return {
    path,
    words: (typeof words === "string" && words.trim()) || fileNameOf(path),
    ...(picture ? {} : { link: true as const }),
  };
}

const isBlank = (node: Tree) =>
  node.tagName === "br" || (node.type === "text" && !node.value?.trim());

/** The files of a line that holds nothing else, in order; none when it holds anything more. */
function onlyFiles(nodes: readonly Tree[]): Tree[] {
  const said = nodes.filter((node) => !isBlank(node));
  return said.every((node) => fileOf(node) !== null) ? said : [];
}

/** A list's item as the line it holds, whether or not Markdown put it into a paragraph. */
function lineOf(item: Tree): readonly Tree[] {
  const inside = (item.children ?? []).filter((node) => !isBlank(node));
  return inside.length === 1 && inside[0]?.tagName === "p"
    ? (inside[0].children ?? [])
    : inside;
}

/** A row of files: AssistantMarkdown draws the element, which no answer can write itself (its HTML stays text). */
const row = (files: readonly ShownFile[]): Tree => ({
  type: "element",
  tagName: "figure",
  properties: { dataFiles: JSON.stringify(files) },
  children: [],
});

/** The files of a row element; none for anything else. */
export function shownFiles(
  node: Pick<Tree, "properties"> | undefined,
): ShownFile[] {
  const files = node?.properties?.dataFiles;
  return typeof files === "string" ? (JSON.parse(files) as ShownFile[]) : [];
}

const BLOCKS = new Set([
  "p",
  "h1",
  "h2",
  "h3",
  "h4",
  "h5",
  "h6",
  "ul",
  "ol",
  "blockquote",
  "table",
  "pre",
]);

/** Puts one answer's files in their places; it remembers what it has shown. */
class Placer {
  private readonly shown = new Set<string>();

  /** Whether the file stands in the answer for the first time. */
  private first(file: ShownFile): boolean {
    if (this.shown.has(file.path)) return false;
    this.shown.add(file.path);
    return true;
  }

  /** `node` with every file in it a link; the pictures met for the first time go to `pictures`, if it is given. */
  private links(node: Tree, pictures: ShownFile[] | null): Tree {
    const file = fileOf(node);
    if (file) {
      if (pictures && isPicture(file.path) && this.first(file))
        pictures.push(file);
      const words = node.tagName === "a" ? (node.children ?? []) : [];
      return {
        type: "element",
        tagName: "button",
        properties: { dataFile: file.path },
        children: words.length ? words : [{ type: "text", value: file.words }],
      };
    }
    if (node.children)
      node.children = node.children.map((child) => this.links(child, pictures));
    return node;
  }

  /** A line of nothing but files: the new ones in a row, the ones shown before as links after it. */
  private filesOnly(found: readonly Tree[]): Tree[] {
    const fresh: ShownFile[] = [];
    const again: Tree[] = [];
    for (const node of found) {
      const file = fileOf(node);
      if (file && this.first(file)) fresh.push(file);
      else {
        if (again.length) again.push({ type: "text", value: " " });
        again.push(this.links(node, null));
      }
    }
    return [
      ...(fresh.length ? [row(fresh)] : []),
      ...(again.length
        ? // react-markdown reads every element's properties: one without them took the page's conversation (WEB-U-985).
          [
            {
              type: "element",
              tagName: "p",
              properties: {},
              children: again,
            },
          ]
        : []),
    ];
  }

  /** One block of the answer, with what stands under it. */
  private block(node: Tree): Tree[] {
    const children = node.children ?? [];
    switch (node.tagName) {
      case "p": {
        const found = onlyFiles(children);
        if (found.length) return this.filesOnly(found);
        break;
      }
      case "ul":
      case "ol": {
        const items = children.filter(({ tagName }) => tagName === "li");
        const found = items.map((item) => onlyFiles(lineOf(item)));
        if (items.length && found.every((line) => line.length))
          return this.filesOnly(found.flat());
        for (const item of items)
          item.children = this.blocks(item.children ?? []);
        return [node];
      }
      case "blockquote":
        node.children = this.blocks(children);
        return [node];
      case "table":
        return [this.links(node, null)];
      case "pre":
        return [node];
    }
    const pictures: ShownFile[] = [];
    const line = this.links(node, pictures);
    return pictures.length ? [line, row(pictures)] : [line];
  }

  /** The blocks of the answer, a quote or a list's item; an item's own words count as one block. Rows side by side join. */
  blocks(nodes: readonly Tree[], last: Tree | null = null): Tree[] {
    const placed: Tree[] = [];
    let pictures: ShownFile[] = [];
    const add = (node: Tree) => {
      const before = placed.findLast((one) => !isBlank(one));
      const more = shownFiles(node);
      if (before && more.length && shownFiles(before).length)
        before.properties = row([...shownFiles(before), ...more]).properties;
      else placed.push(node);
    };
    const under = () => {
      if (pictures.length) add(row(pictures));
      pictures = [];
    };
    for (const node of nodes) {
      if (node === last) {
        placed.push(this.links(node, null));
      } else if (BLOCKS.has(node.tagName ?? "")) {
        under();
        for (const one of this.block(node)) add(one);
      } else {
        placed.push(this.links(node, pictures));
      }
    }
    under();
    return placed;
  }
}

/**
 * Rehype plugin: the answer's files take their places (WEB-U-761). Alone on a line, or with nothing but files, they form a
 * row; a picture in a sentence stands under it, its words a link; any other file is a link. The kind of file decides, not
 * whether it was written as a picture or as a link. While `writing`, the last block may still change into something else,
 * so its files are only links and nothing is asked for (WEB-U-766).
 */
export function placeFiles({ writing }: { writing: boolean }) {
  return (tree: Tree) => {
    const nodes = tree.children ?? [];
    const last = writing ? nodes.findLast((node) => !isBlank(node)) : null;
    tree.children = new Placer().blocks(nodes, last ?? null);
  };
}
