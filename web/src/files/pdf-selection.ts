// Marking a PDF's text with the mouse. Each run of the text layer stands on its own, so past the end of a line the mouse
// is over nothing, and the browser then takes the layer's beginning or the next line as the selection's end: the last
// line copied as nothing, the first with the second (WEB-E2E-372). As pdf.js's own viewer does it (its
// TextLayerBuilder, which we don't load), an empty element that can't be marked lies behind the text while the person
// marks, and there the selection stays where it was.

/**
 * Whether the browser keeps a selection at an element that can't be marked; Safari and Chromium before 148 don't, and
 * the way they need takes Firefox's selection away. In Firefox a fast mouse can lose a line's last letters.
 */
function keepsByItself(layer: Element): boolean {
  if (getComputedStyle(layer).getPropertyValue("-moz-user-select") !== "")
    return true;
  const chromium = /\bChrome\/(\d+)\b/.exec(navigator.userAgent)?.[1];
  return chromium !== undefined && Number(chromium) >= 148;
}

/** The run of text the selection's moving end is in, and whether that is its beginning. */
function movingEnd(range: Range, before: Range | undefined) {
  const start =
    before !== undefined &&
    (range.compareBoundaryPoints(Range.END_TO_END, before) === 0 ||
      range.compareBoundaryPoints(Range.START_TO_END, before) === 0);
  let node: Node | null = start ? range.startContainer : range.endContainer;
  if (node.nodeType === Node.TEXT_NODE) node = node.parentNode;
  // An end at a run's very beginning belongs to the text before it.
  if (!start && range.endOffset === 0)
    do {
      while (node && !node.previousSibling) node = node.parentNode;
      node = node?.previousSibling ?? null;
    } while (node && node.childNodes.length === 0);
  return { node, start };
}

/** Keeps what is marked in `layers`, the drawn pages' text layers, until `signal`; a page drawn later is added. */
export function keepSelection(document: Document, signal: AbortSignal) {
  const ends = new Map<Element, HTMLElement>();
  const rest = () => {
    for (const [layer, end] of ends) {
      layer.append(end);
      end.style.userSelect = "";
      layer.classList.remove("selecting");
    }
  };
  let down = false;
  let before: Range | undefined;
  const up = () => {
    down = false;
    rest();
  };
  document.addEventListener("pointerdown", () => (down = true), { signal });
  document.addEventListener("pointerup", up, { signal });
  document.addEventListener("pointercancel", up, { signal });
  document.defaultView?.addEventListener("blur", up, { signal });
  document.addEventListener(
    "selectionchange",
    () => {
      const selection = document.getSelection();
      if (!down || !selection || selection.rangeCount === 0) return rest();
      const range = selection.getRangeAt(0);
      for (const layer of ends.keys())
        layer.classList.toggle("selecting", range.intersectsNode(layer));
      const [first] = ends.keys();
      if (!first || keepsByItself(first)) return;
      const { node, start } = movingEnd(range, before);
      const layer = node?.parentElement?.closest(".textLayer");
      const end = layer && ends.get(layer);
      if (node && end) {
        end.style.userSelect = "text";
        node.parentElement?.insertBefore(end, start ? node : node.nextSibling);
      }
      before = range.cloneRange();
    },
    { signal },
  );
  return (layer: HTMLElement) => {
    const end = document.createElement("div");
    end.className = "endOfContent";
    layer.append(end);
    ends.set(layer, end);
    layer.addEventListener(
      "mousedown",
      () => layer.classList.add("selecting"),
      { signal },
    );
  };
}
