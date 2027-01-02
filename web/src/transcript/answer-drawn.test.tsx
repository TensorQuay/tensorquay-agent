// WEB-U-985, WEB-U-986 (2 January 2027): an answer named one file twice, and the whole conversation gave way to "This panel
// could not be displayed.", also after a reload.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen } from "@testing-library/react";
import Markdown from "react-markdown";
import remarkGfm from "remark-gfm";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { AnswerFiles } from "./answer-files";
import { AssistantMarkdown } from "./AssistantMarkdown";
import { placeFiles, type Tree } from "./place-files";
import "./ShownFiles";

const { tries, whole } = vi.hoisted(() => ({
  tries: vi.fn(),
  whole: { now: false },
}));
vi.mock("./CodeBlock", async (importOriginal) => {
  const real = await importOriginal<typeof import("./CodeBlock")>();
  return {
    CodeBlock: (props: Parameters<typeof real.CodeBlock>[0]) => {
      if (props.language === "boom") {
        tries();
        if (!whole.now) throw new Error("can't be drawn");
      }
      return <real.CodeBlock {...props} />;
    },
  };
});

const svg =
  '<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 12 9">\n  <path d="M1 1 C 2 2, 4 2, 5 1" style="fill:none"/>\n</svg>';
const S = "![Dragon](dragon.svg)";
const P = "![Dragon](/workspace/dragon.png)";
const D = "[dragon.pdf](dragon.pdf)";

/** Answers with a picture, a drawing and a document in every place Markdown has for them. */
const ANSWERS: Record<string, string> = {
  // As a model wrote it on 2 January 2027, asked for a drawing and "show me".
  "the dragon":
    "## 🐉 Jade Dragon\n\nAn original vector illustration featuring emerald scales, golden horns, fiery accents, and a glowing harvest moon.\n\n![Jade Dragon illustration](dragon.png)\n\n### Download\n\n- [SVG — Editable, infinitely scalable vector](dragon.svg)\n- [PNG — High-resolution image (1200 × 1200)](dragon.png)\n- [PDF — Print-ready vector artwork](dragon.pdf)",
  "a picture twice": `${P}\n\n${P}`,
  "a picture, then the list of files": `Here it is:\n\n${P}\n\n- [dragon.png](dragon.png)\n- ${D}\n- ${D}`,
  "the same files in lines and lists": `${P}\n\n- ${P}\n- ${S}\n\n${P} ${S}\n\n> ${S}\n>\n> - ${P}`,
  "a link twice": `${D}\n\n${D}`,
  "a file twice in a quote": `> ${P}\n>\n> ${P}`,
  "a file twice in a list's item": `- Here:\n\n  ${P}\n\n  ${P}\n- ${D}\n\n  ${D}`,
  pictures: `Here is your dragon:\n\n${S}\n\n${P}\n\n${D}`,
  "one line": `${S} ${P} ${D}`,
  "a loose list": `- ${S}\n\n  more\n\n- ${P}\n\n- ${D}`,
  "a numbered list": `1. **SVG**: [dragon.svg](dragon.svg)\n2. ${P}\n   - ${D}`,
  "a table": `| File | Shown |\n|:--|--:|\n| [dragon.svg](dragon.svg) | ${S} |\n| ${D} | pdf |`,
  "bold and headings": `## ${P}\n\n**${P}** and *${S}*\n\n***${D}***`,
  "a linked picture": `[${P}](dragon.pdf) [![b](dragon.png)](https://example.com)`,
  "the drawing's code": `${P}\n\n\`\`\`svg\n${svg}\n\`\`\`\n\n${D}`,
  "the drawing itself": `${svg}\n\n${P} <img src="dragon.png" style="a:b:c">`,
  "addresses with data": `![Dragon](data:image/svg+xml;utf8,${encodeURIComponent(svg)}) ![x](sandbox:/workspace/dragon.png)`,
  "notes and references": `![Dragon][d] and [the file][d] [^1]\n\n[d]: dragon.png "A dragon"\n\n[^1]: ${P}\n\n    ${D}`,
  "nothing in them": `![](dragon.png)\n\n![]()\n\n[]()\n\n-\n- ${P}\n-\n\n>\n\n|a|\n|-|\n||`,
  "odd names": "![x](dragon%2.png) ![x](constructor) [y](__proto__.png)",
};

const client = new QueryClient();
const answer = (text: string, writing = false) => (
  <QueryClientProvider client={client}>
    <AnswerFiles
      conversationId="c"
      onOpenFile={() => undefined}
      endedAt={writing ? null : "2026-01-01T00:00:00Z"}
    >
      <AssistantMarkdown text={text} caret={writing} />
    </AnswerFiles>
  </QueryClientProvider>
);
const tick = () => new Promise((done) => setTimeout(done));

afterEach(() => vi.restoreAllMocks());
beforeEach(() => {
  vi.stubGlobal("fetch", () => Promise.reject(new TypeError("no network")));
});

/** Every element of an answer's tree, as react-markdown gets it from placeFiles. */
function elementsOf(text: string, writing: boolean) {
  const found: Tree[] = [];
  const walk = (node: Tree) => {
    if (node.type === "element") found.push(node);
    node.children?.forEach(walk);
  };
  try {
    Markdown({
      children: text,
      remarkPlugins: [remarkGfm],
      rehypePlugins: [[placeFiles, { writing }], () => walk],
    });
  } catch {
    // What it makes of them is the next case's.
  }
  return found;
}

// Each kind alone, and with every file in it named a second time below.
const TWICE = Object.entries(ANSWERS).flatMap(([what, text]) => [
  [what, text] as const,
  [`${what}, all of it twice`, `${text}\n\n${text}`] as const,
]);

describe("WEB-U-985 every answer can be drawn", () => {
  it.each(TWICE)("%s: each element has its properties", (_what, text) => {
    for (const writing of [true, false]) {
      const elements = elementsOf(text, writing);
      expect(elements.length).toBeGreaterThan(0);
      for (const element of elements)
        expect(element.properties, element.tagName).toBeTypeOf("object");
    }
  });

  it.each(TWICE)(
    "%s: at every letter as it's written, and kept",
    async (_what, text) => {
      // React tells here of whatever was thrown, also where a boundary caught it.
      const told = vi
        .spyOn(console, "error")
        .mockImplementation(() => undefined);
      const view = render(answer("", true));
      for (let end = 1; end <= text.length; end += 1)
        view.rerender(answer(text.slice(0, end), true));
      await tick();
      view.rerender(answer(text));
      await tick();
      view.unmount();
      render(answer(text));
      await tick();
      expect(told.mock.calls).toEqual([]);
    },
  );
});

describe("WEB-U-986 an answer that can't be drawn", () => {
  const BOOM = "Look **here**:\n\n```boom\nx\n```";

  beforeEach(() => {
    tries.mockClear();
    whole.now = false;
    vi.spyOn(console, "error").mockImplementation(() => undefined);
  });

  it("stands as its words, and the answers beside it as they are", () => {
    render(
      <>
        {answer("**First** answer")}
        {answer(BOOM)}
        {answer("**Last** answer")}
      </>,
    );
    const words = screen.getByText(/Look \*\*here\*\*/);
    expect(words.textContent).toBe(BOOM);
    expect(words).toHaveClass("message-text");
    expect(screen.getByText("First").tagName).toBe("STRONG");
    expect(screen.getByText("Last").tagName).toBe("STRONG");
  });

  it("is drawn again with its next words", () => {
    const view = render(answer(BOOM, true));
    expect(screen.getByText(/Look \*\*here\*\*/)).toBeVisible();
    view.rerender(answer(BOOM.replace("```boom", "```bash"), true));
    expect(screen.getByText("here").tagName).toBe("STRONG");
    expect(screen.queryByText(/\*\*here\*\*/)).toBeNull();
  });

  it("is drawn again once it is finished", () => {
    const view = render(answer(BOOM, true));
    whole.now = true;
    view.rerender(answer(BOOM));
    expect(screen.getByText("here").tagName).toBe("STRONG");
  });

  it("isn't tried again by itself, nor as the page is drawn again", async () => {
    const view = render(answer(BOOM));
    const before = tries.mock.calls.length;
    expect(before).toBeGreaterThan(0);
    for (let times = 0; times < 5; times += 1) {
      view.rerender(answer(BOOM));
      await tick();
    }
    expect(tries).toHaveBeenCalledTimes(before);
  });
});
