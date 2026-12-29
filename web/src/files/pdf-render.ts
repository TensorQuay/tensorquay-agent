// The PDF view's pdf.js side, in its own module so pdf.js loads only when a PDF opens. The document is untrusted:
// pdf.js 6 has no eval path at all (the isEvalSupported option is gone with it), its JavaScript never runs (the core
// renderer runs no document scripts; the scripting sandbox is a viewer component we don't load), XFA forms are off, and
// pages are drawn to canvas with their text laid over them as plain text (pdf.js's text layer, WEB-U-277): a screen
// reader reads it and a person can select it. No annotation layer and no images handler, so no link in a PDF is ever
// clickable. The bytes arrive as an ArrayBuffer; the PDF never gets a URL of its own. The worker is a chunk of this
// build, served from our own origin.
import {
  getDocument,
  GlobalWorkerOptions,
  TextLayer,
  version,
} from "pdfjs-dist";

import { keepSelection } from "./pdf-selection";

/** The pages a preview draws; the note says how many there are. */
export const MAX_PAGES = 20;

/** How long a document may take to let the worker go; one that has died or hangs never answers. */
const LET_GO_MS = 5_000;

let worker: Worker | undefined;
function workerPort(): Worker {
  worker ??= new Worker(
    new URL("pdfjs-dist/build/pdf.worker.min.mjs", import.meta.url),
    { type: "module" },
  );
  return worker;
}

/** Lets a document go: settles when the worker is free again, or when it was given up for a new one. */
function release(task: { destroy: () => Promise<void> }): Promise<void> {
  return new Promise((resolve) => {
    const limit = setTimeout(() => {
      worker?.terminate();
      worker = undefined;
      resolve();
    }, LET_GO_MS);
    void task
      .destroy()
      .catch(() => undefined)
      .then(() => {
        clearTimeout(limit);
        resolve();
      });
  });
}

/** Settles once the drawing before has ended or was stopped, and its document has let the worker go. */
let before: Promise<unknown> = Promise.resolve();

/**
 * Draws the first pages of `bytes` into `into`, each `width` CSS pixels wide, and says how many pages there are.
 * `signal` stops it (the view closed or the file changed).
 *
 * One document at a time (WEB-U-639): they share one worker, pdf.js opens none on it while the last one is being let
 * go, and letting one go would take the worker from any other.
 */
export async function renderPdf(
  bytes: ArrayBuffer,
  into: HTMLElement,
  width: number,
  label: (page: number) => string,
  signal: AbortSignal,
): Promise<{ pages: number; shown: number }> {
  const turn = before;
  const { promise, resolve: pass } = Promise.withResolvers<unknown>();
  before = promise;
  try {
    await turn;
    // Stopped while it waited: there is nothing to draw.
    signal.throwIfAborted();
    return await draw(bytes, into, width, label, signal, pass);
  } finally {
    // For a drawing that opened no document; the others have passed the turn on themselves.
    pass(undefined);
  }
}

/** One drawing, whose turn it is; `pass` gets what the next one has to wait for. */
async function draw(
  bytes: ArrayBuffer,
  into: HTMLElement,
  width: number,
  label: (page: number) => string,
  signal: AbortSignal,
  pass: (gone: Promise<unknown>) => void,
): Promise<{ pages: number; shown: number }> {
  GlobalWorkerOptions.workerPort = workerPort();
  const task = getDocument({
    // A copy: pdf.js takes the buffer over, and the query cache keeps the original for a remount.
    data: new Uint8Array(bytes.slice(0)),
    enableXfa: false,
    // The standard fonts' data and the CMaps from our own origin, for this exact pdf.js (scripts/sync-pdfjs.mjs): no
    // CDN, under the app's font-src and connect-src 'self'.
    standardFontDataUrl: `${window.location.origin}/pdfjs/${version}/standard_fonts/`,
    cMapUrl: `${window.location.origin}/pdfjs/${version}/cmaps/`,
    cMapPacked: true,
  });
  let gone: Promise<void> | undefined;
  const letGo = () => pass((gone ??= release(task)));
  // A stopped drawing passes its turn on from here: on a worker that has died it never reaches its end.
  signal.addEventListener("abort", letGo);
  try {
    const document = await task.promise;
    const shown = Math.min(document.numPages, MAX_PAGES);
    const ratio = window.devicePixelRatio || 1;
    const selectable = keepSelection(into.ownerDocument, signal);
    for (let number = 1; number <= shown && !signal.aborted; number++) {
      const page = await document.getPage(number);
      // The page: a group named "Page N" holding its picture, hidden from assistive technology, and its text over it.
      const frame = into.ownerDocument.createElement("div");
      frame.className = "file-pdf-page";
      frame.setAttribute("role", "group");
      frame.setAttribute("aria-label", label(number));
      into.append(frame);
      // The box is `width` wide with its border; the picture and its text fit inside the border (WEB-U-484).
      const edges = getComputedStyle(frame);
      const picture =
        width -
        (parseFloat(edges.borderLeftWidth) || 0) -
        (parseFloat(edges.borderRightWidth) || 0);
      const scale = picture / page.getViewport({ scale: 1 }).width;
      const viewport = page.getViewport({ scale: scale * ratio });
      frame.style.width = `${Math.floor(width)}px`;
      // What pdf.js's text layer sizes itself and its text by: the page's CSS scale, rounded to whole pixels.
      frame.style.setProperty("--total-scale-factor", String(scale));
      frame.style.setProperty("--scale-round-x", "1px");
      frame.style.setProperty("--scale-round-y", "1px");
      const canvas = into.ownerDocument.createElement("canvas");
      canvas.width = Math.floor(viewport.width);
      canvas.height = Math.floor(viewport.height);
      canvas.style.width = `${Math.floor(viewport.width / ratio)}px`;
      canvas.setAttribute("aria-hidden", "true");
      const text = into.ownerDocument.createElement("div");
      text.className = "textLayer";
      frame.append(canvas, text);
      await page.render({ canvas, viewport }).promise;
      // Its text as plain text over the picture, at the CSS scale (pdf.js applies the screen's density itself).
      if (!signal.aborted) {
        await new TextLayer({
          textContentSource: page.streamTextContent(),
          container: text,
          viewport: page.getViewport({ scale }),
        }).render();
        selectable(text);
      }
      page.cleanup();
    }
    return { pages: document.numPages, shown };
  } finally {
    signal.removeEventListener("abort", letGo);
    // The pages stay drawn; the document, its worker port and memory go, and then the next drawing begins.
    letGo();
  }
}
