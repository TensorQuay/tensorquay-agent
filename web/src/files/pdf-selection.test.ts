import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { keepSelection } from "./pdf-selection";

const SAFARI =
  "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/26.0 Safari/605.1.15";
const chrome = (version: number) =>
  `Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/${version}.0.0.0 Safari/537.36`;

let stop: AbortController;
let layer: HTMLElement;

/** A drawn page's text layer with one run of text per line, as pdf.js makes it. */
function page(...lines: string[]) {
  const made = document.createElement("div");
  made.className = "textLayer";
  for (const line of lines) {
    const run = document.createElement("span");
    run.textContent = line;
    made.append(run);
  }
  document.body.append(made);
  return made;
}
const run = (index: number, of = layer) =>
  of.querySelectorAll("span")[index]!.firstChild!;
const end = (of = layer) => of.querySelector<HTMLElement>(".endOfContent")!;
const pointer = (type: string) =>
  document.dispatchEvent(new Event(type, { bubbles: true }));
/** The browser marks from one place to another and tells the page of it. */
function mark(from: [Node, number], to: [Node, number]) {
  document.getSelection()!.setBaseAndExtent(...from, ...to);
  document.dispatchEvent(new Event("selectionchange"));
}

beforeEach(() => {
  stop = new AbortController();
  vi.spyOn(navigator, "userAgent", "get").mockReturnValue(SAFARI);
  layer = page("First line", "Second line", "Third line");
  keepSelection(document, stop.signal)(layer);
});
afterEach(() => {
  stop.abort();
  document.getSelection()?.removeAllRanges();
  document.body.replaceChildren();
  vi.restoreAllMocks();
});

// WEB-E2E-372's rules one by one; what is really copied is seen in the browsers themselves (pdf-select*.spec.ts).
describe("WEB-E2E-372 the element that holds a PDF's selection where it was", () => {
  it("stands last in the layer, and covers the page only from the press to the release", () => {
    expect(layer.lastElementChild).toBe(end());
    expect(layer).not.toHaveClass("selecting");
    layer.dispatchEvent(new Event("mousedown", { bubbles: true }));
    expect(layer).toHaveClass("selecting");
    pointer("pointerup");
    expect(layer).not.toHaveClass("selecting");
  });

  it("goes right behind the line the mouse marks to, and back to its place on release", () => {
    pointer("pointerdown");
    mark([run(0), 0], [run(1), 6]);
    expect(run(1).parentElement!.nextSibling).toBe(end());
    expect(end().style.userSelect).toBe("text");
    pointer("pointerup");
    expect(layer.lastElementChild).toBe(end());
    expect(end().style.userSelect).toBe("");
  });

  it("goes before the line when the mouse marks upwards", () => {
    pointer("pointerdown");
    mark([run(2), 5], [run(2), 2]);
    mark([run(2), 5], [run(1), 3]);
    expect(run(1).parentElement!.previousSibling).toBe(end());
  });

  it("counts an end at a line's very beginning to the line before it", () => {
    pointer("pointerdown");
    mark([run(0), 0], [run(1), 0]);
    expect(run(0).parentElement!.nextSibling).toBe(end());
  });

  it("covers every page the marked text goes over, a page drawn later too", () => {
    stop.abort();
    stop = new AbortController();
    const selectable = keepSelection(document, stop.signal);
    const later = page("Next page");
    const beyond = page("Not marked");
    for (const each of [layer, later, beyond]) selectable(each);
    pointer("pointerdown");
    mark([run(2), 0], [run(0, later), 4]);
    expect(layer).toHaveClass("selecting");
    expect(later).toHaveClass("selecting");
    expect(beyond).not.toHaveClass("selecting");
    expect(run(0, later).parentElement!.nextSibling).toBe(end(later));
  });

  it("leaves a selection made without the mouse alone", () => {
    mark([run(0), 0], [run(1), 6]);
    expect(layer).not.toHaveClass("selecting");
    expect(layer.lastElementChild).toBe(end());
  });

  it.each([
    [147, false],
    [148, true],
  ])("in Chromium %i the element stays in its place: %s", (version, stays) => {
    vi.spyOn(navigator, "userAgent", "get").mockReturnValue(chrome(version));
    pointer("pointerdown");
    mark([run(0), 0], [run(1), 6]);
    expect(layer).toHaveClass("selecting");
    expect(layer.lastElementChild === end()).toBe(stays);
  });

  it("does nothing more once the preview is closed", () => {
    stop.abort();
    pointer("pointerdown");
    mark([run(0), 0], [run(1), 6]);
    expect(layer).not.toHaveClass("selecting");
    expect(layer.lastElementChild).toBe(end());
  });
});
