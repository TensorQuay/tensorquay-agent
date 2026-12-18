import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

// pdf.js itself draws in the browser spec (page-sheet-previews, WEB-U-091); here it is stood in, to check what this
// module asks of it: the options, the worker, the pages drawn and what is let go.
const destroy = vi.fn(() => Promise.resolve());
const getDocument = vi.fn();
const GlobalWorkerOptions: { workerPort?: unknown } = {};
/** pdf.js's text layer, stood in: what each page asked it to lay out, and its text put in place. */
const layers: {
  textContentSource: unknown;
  container: HTMLElement;
  viewport: { width: number };
}[] = [];
class TextLayer {
  constructor(
    readonly options: {
      textContentSource: unknown;
      container: HTMLElement;
      viewport: { width: number };
    },
  ) {
    layers.push(options);
  }
  render() {
    const span = document.createElement("span");
    span.textContent = "Quarterly report";
    this.options.container.append(span);
    return Promise.resolve();
  }
}
vi.mock("pdfjs-dist", () => ({
  getDocument,
  GlobalWorkerOptions,
  TextLayer,
  version: "6.3.289",
}));

const workers: unknown[] = [];
class FakeWorker {
  readonly terminate = vi.fn();
  constructor(
    readonly url: URL,
    readonly options: WorkerOptions,
  ) {
    workers.push(this);
  }
}

/** A stand-in document of `pages` pages, each 600 × 800 at scale 1. */
function documentOf(pages: number) {
  const drawn: number[] = [];
  const cleaned: number[] = [];
  const page = (number: number) => ({
    getViewport: ({ scale }: { scale: number }) => ({
      width: 600 * scale,
      height: 800 * scale,
    }),
    render: () => {
      drawn.push(number);
      return { promise: Promise.resolve() };
    },
    cleanup: () => cleaned.push(number),
    streamTextContent: () => `text of page ${number}`,
  });
  getDocument.mockImplementation(() => ({
    promise: Promise.resolve({
      numPages: pages,
      getPage: (number: number) => Promise.resolve(page(number)),
    }),
    destroy,
  }));
  return { drawn, cleaned };
}

beforeEach(() => {
  vi.stubGlobal("Worker", FakeWorker);
  vi.stubGlobal("devicePixelRatio", 2);
  getDocument.mockReset();
  destroy.mockClear();
  layers.length = 0;
});
afterEach(() => vi.unstubAllGlobals());

const label = (page: number) => `Page ${page}`;

describe("WEB-U-091 pdf-render", () => {
  it("draws every page of a short PDF at the width asked, sharp on a dense screen, then lets the document go", async () => {
    const { renderPdf } = await import("./pdf-render");
    const { drawn, cleaned } = documentOf(2);
    const into = document.createElement("div");
    const bytes = new TextEncoder().encode("%PDF").buffer;
    const done = await renderPdf(
      bytes,
      into,
      300,
      label,
      new AbortController().signal,
    );
    expect(done).toEqual({ pages: 2, shown: 2 });
    expect(drawn).toEqual([1, 2]);
    expect(cleaned).toEqual([1, 2]);
    // WEB-U-277: each page is a group named for it, its picture hidden from assistive technology and its text laid
    // over it by pdf.js's text layer, at the page's CSS scale, from the page's own text.
    const pages = [...into.querySelectorAll<HTMLElement>(".file-pdf-page")];
    expect(pages.map((page) => page.getAttribute("role"))).toEqual([
      "group",
      "group",
    ]);
    expect(pages.map((page) => page.getAttribute("aria-label"))).toEqual([
      "Page 1",
      "Page 2",
    ]);
    expect(pages[0]?.style.getPropertyValue("--total-scale-factor")).toBe(
      "0.5",
    );
    const canvases = [...into.querySelectorAll("canvas")];
    expect(canvases[0]?.getAttribute("aria-hidden")).toBe("true");
    expect(canvases[0]?.getAttribute("role")).toBeNull();
    expect(layers.map((layer) => layer.textContentSource)).toEqual([
      "text of page 1",
      "text of page 2",
    ]);
    expect(layers[0]?.container.className).toBe("textLayer");
    expect(layers[0]?.container.parentElement).toBe(pages[0]);
    expect(layers[0]?.viewport.width).toBe(300);
    expect(pages[0]).toHaveTextContent("Quarterly report");
    // Nothing in the page is a link or a control.
    expect(into.querySelector("a, button, input, [role='link']")).toBeNull();
    // 300 CSS pixels wide, drawn at twice that for the screen's density.
    expect(canvases[0]?.width).toBe(600);
    expect(canvases[0]?.height).toBe(800);
    expect(canvases[0]?.style.width).toBe("300px");
    // The document's options: XFA forms off, and its own copy of the bytes.
    const [options] = getDocument.mock.calls[0] as [
      {
        data: Uint8Array;
        enableXfa: boolean;
        standardFontDataUrl: string;
        cMapUrl: string;
        cMapPacked: boolean;
      },
    ];
    expect(options.enableXfa).toBe(false);
    // WEB-E2E-030: the standard fonts' data and the CMaps from our own origin, for this exact pdf.js.
    expect(options.standardFontDataUrl).toBe(
      `${window.location.origin}/pdfjs/6.3.289/standard_fonts/`,
    );
    expect(options.cMapUrl).toBe(
      `${window.location.origin}/pdfjs/6.3.289/cmaps/`,
    );
    expect(options.cMapPacked).toBe(true);
    expect(new TextDecoder().decode(options.data)).toBe("%PDF");
    expect(options.data.buffer).not.toBe(bytes);
    expect(destroy).toHaveBeenCalledOnce();
  });

  // WEB-U-484: a page's box is the width asked, its border included; its picture and text fit inside the border, so the
  // pages never run past the panel's edge.
  it("WEB-U-484 fits each page, its border included, in the width asked", async () => {
    const { renderPdf } = await import("./pdf-render");
    documentOf(1);
    const style = document.createElement("style");
    style.textContent =
      ".file-pdf-page { border: 1px solid; box-sizing: border-box; }";
    document.head.append(style);
    const into = document.createElement("div");
    document.body.append(into);
    try {
      await renderPdf(
        new ArrayBuffer(4),
        into,
        300,
        label,
        new AbortController().signal,
      );
      const page = into.querySelector<HTMLElement>(".file-pdf-page");
      expect(page?.style.width).toBe("300px");
      const canvas = into.querySelector("canvas");
      expect(canvas?.style.width).toBe("298px");
      expect(canvas?.width).toBe(596);
      expect(page?.style.getPropertyValue("--total-scale-factor")).toBe(
        String(298 / 600),
      );
      expect(layers[0]?.viewport.width).toBe(298);
    } finally {
      into.remove();
      style.remove();
    }
  });

  it("draws only the first 20 pages of a long one, and says how many there are", async () => {
    const { renderPdf, MAX_PAGES } = await import("./pdf-render");
    const { drawn } = documentOf(140);
    const into = document.createElement("div");
    const done = await renderPdf(
      new ArrayBuffer(4),
      into,
      300,
      label,
      new AbortController().signal,
    );
    expect(MAX_PAGES).toBe(20);
    expect(done).toEqual({ pages: 140, shown: 20 });
    expect(drawn).toHaveLength(20);
  });

  it("runs pdf.js in one module worker of this build, made once", async () => {
    const { renderPdf } = await import("./pdf-render");
    documentOf(1);
    const into = document.createElement("div");
    await renderPdf(
      new ArrayBuffer(4),
      into,
      300,
      label,
      new AbortController().signal,
    );
    await renderPdf(
      new ArrayBuffer(4),
      into,
      300,
      label,
      new AbortController().signal,
    );
    expect(workers).toHaveLength(1);
    const worker = workers[0] as FakeWorker;
    expect(worker.options).toEqual({ type: "module" });
    expect(worker.url.pathname).toMatch(/pdf\.worker\.min\.mjs$/);
    expect(GlobalWorkerOptions.workerPort).toBe(worker);
  });

  it("stops drawing when told to, and lets the document go", async () => {
    const { renderPdf } = await import("./pdf-render");
    const { drawn } = documentOf(5);
    const stop = new AbortController();
    const into = document.createElement("div");
    // The view closes as the second page begins.
    const closing = (page: number) => {
      if (page === 2) stop.abort();
      return label(page);
    };
    await renderPdf(new ArrayBuffer(4), into, 300, closing, stop.signal);
    expect(drawn).toEqual([1, 2]);
    expect(destroy).toHaveBeenCalled();
  });

  it("passes pdf.js's own error on, so the panel can say what went wrong", async () => {
    const { renderPdf } = await import("./pdf-render");
    const failure = Object.assign(new Error("bad"), {
      name: "InvalidPDFException",
    });
    getDocument.mockImplementation(() => ({
      promise: Promise.reject(failure),
      destroy,
    }));
    await expect(
      renderPdf(
        new ArrayBuffer(4),
        document.createElement("div"),
        300,
        label,
        new AbortController().signal,
      ),
    ).rejects.toBe(failure);
    expect(destroy).toHaveBeenCalled();
  });
});

// WEB-U-639: Expand, the divider or a view opened again draws a PDF while the one before still draws or is being let
// go. All documents share one worker, and pdf.js refuses a new one until the last destroy() has settled; a destroy()
// that settles also takes the worker from any other document. The stand-in here does as pdf.js 6.3.289 does.
describe("WEB-U-639 pdf-render draws one document at a time", () => {
  interface Opened {
    /** The width its pages were drawn at, page by page. */
    widths: number[];
    /** Lets its held first page finish. */
    draw: () => void;
    /** Settles its destroy(), which pdf.js does only once its worker has answered. */
    gone: () => void;
    /** Fails its destroy(). */
    stuck: () => void;
  }
  let opened: Opened[];
  /** The workers with a document being let go; pdf.js remembers it per worker. */
  let leaving: Set<unknown>;
  let open: number;
  let mostOpen: number;
  let renderPdf: (typeof import("./pdf-render"))["renderPdf"];

  beforeEach(async () => {
    opened = [];
    leaving = new Set();
    open = mostOpen = 0;
    workers.length = 0;
    // A new module for each case: one that leaves a document behind can't fail the next.
    vi.resetModules();
    ({ renderPdf } = await import("./pdf-render"));
    getDocument.mockImplementation(() => pdfjs());
  });

  /** A document of 2 pages whose first page is held; with `failure`, one that can't be opened; `dead`, one whose worker
   *  never answers. */
  function pdfjs(failure?: Error, dead = false) {
    const port = GlobalWorkerOptions.workerPort;
    if (leaving.has(port))
      throw new Error("PDFWorker.create - the worker is being destroyed.");
    const held = Promise.withResolvers<void>();
    const left = Promise.withResolvers<void>();
    held.promise.catch(() => undefined);
    const widths: number[] = [];
    let destroyed = false;
    open++;
    mostOpen = Math.max(mostOpen, open);
    const settle = (then: () => void) => () => {
      leaving.delete(port);
      open--;
      then();
    };
    opened.push({
      widths,
      draw: held.resolve,
      gone: settle(left.resolve),
      stuck: settle(() => left.reject(new Error("the worker didn't answer"))),
    });
    return {
      promise: dead
        ? new Promise<never>(() => undefined)
        : failure
          ? Promise.reject(failure)
          : Promise.resolve({
              numPages: 2,
              getPage: (number: number) =>
                Promise.resolve({
                  getViewport: ({ scale }: { scale: number }) => ({
                    width: 600 * scale,
                    height: 800 * scale,
                  }),
                  render: ({ viewport }: { viewport: { width: number } }) => {
                    widths.push(viewport.width / 2);
                    return {
                      promise: number === 1 ? held.promise : Promise.resolve(),
                    };
                  },
                  cleanup: () => undefined,
                  streamTextContent: () => "text",
                }),
            }),
      destroy: () => {
        if (!destroyed) {
          destroyed = true;
          leaving.add(port);
          held.reject(new Error("Rendering cancelled"));
        }
        return left.promise;
      },
    };
  }

  /** A drawing as the preview asks for it, its end kept so that a refusal is never unhandled. */
  function view(width: number) {
    const stop = new AbortController();
    const into = document.createElement("div");
    const end = renderPdf(
      new ArrayBuffer(4),
      into,
      width,
      label,
      stop.signal,
    ).then(
      (done) => done,
      (error: unknown) => error,
    );
    return { end, into, stop: () => stop.abort() };
  }
  const turns = () => new Promise((resolve) => setTimeout(resolve, 0));
  const done = { pages: 2, shown: 2 };

  it("draws again when the width changes during the drawing", async () => {
    const first = view(300);
    await turns();
    expect(opened).toHaveLength(1);
    first.stop();
    const second = view(600);
    await turns();
    opened[0]!.gone();
    await turns();
    opened[1]?.draw();
    expect(await second.end).toEqual(done);
    expect(second.into.querySelectorAll(".file-pdf-page")).toHaveLength(2);
    expect(opened[1]!.widths).toEqual([600, 600]);
  });

  it("draws again just after the drawing has ended, which says so without waiting for its document to go", async () => {
    const first = view(300);
    await turns();
    opened[0]!.draw();
    // Its destroy() hasn't settled: the pages stand, so the view says so at once.
    expect(await first.end).toEqual(done);
    expect(leaving.size).toBe(1);
    first.stop();
    const second = view(600);
    await turns();
    opened[0]!.gone();
    await turns();
    opened[1]?.draw();
    expect(await second.end).toEqual(done);
  });

  it("draws only the last of three widths in a row", async () => {
    const first = view(300);
    await turns();
    first.stop();
    const second = view(400);
    second.stop();
    const third = view(500);
    await turns();
    opened[0]!.gone();
    await turns();
    opened[1]?.draw();
    expect(await third.end).toEqual(done);
    expect(opened.map((each) => each.widths)).toEqual([[300], [500, 500]]);
    expect(second.into.childElementCount).toBe(0);
  });

  it("asks for no document when it is stopped while it waits", async () => {
    const first = view(300);
    await turns();
    const second = view(400);
    await turns();
    second.stop();
    opened[0]!.draw();
    expect(await first.end).toEqual(done);
    opened[0]!.gone();
    await second.end;
    await turns();
    expect(getDocument).toHaveBeenCalledOnce();
    // And it holds nobody up.
    const third = view(500);
    await turns();
    opened[1]?.draw();
    expect(await third.end).toEqual(done);
  });

  it("keeps a second preview's document until the first one has gone", async () => {
    const first = view(300);
    const second = view(400);
    await turns();
    opened[0]!.draw();
    expect(await first.end).toEqual(done);
    opened[0]!.gone();
    await turns();
    opened[1]!.draw();
    expect(await second.end).toEqual(done);
    expect(mostOpen).toBe(1);
  });

  it("draws the next one when a destroy() fails", async () => {
    const first = view(300);
    await turns();
    opened[0]!.draw();
    await first.end;
    const second = view(400);
    await turns();
    opened[0]!.stuck();
    await turns();
    opened[1]?.draw();
    expect(await second.end).toEqual(done);
  });

  it("still says that a PDF is damaged, at once, and draws the next one", async () => {
    const damaged = Object.assign(new Error("bad"), {
      name: "InvalidPDFException",
    });
    getDocument.mockImplementationOnce(() => pdfjs(damaged));
    const first = view(300);
    expect(await first.end).toBe(damaged);
    const second = view(400);
    await turns();
    opened[0]!.gone();
    await turns();
    opened[1]?.draw();
    expect(await second.end).toEqual(done);
  });

  it("draws the next one when pdf.js refuses to open a document at all", async () => {
    const refused = new Error("no worker");
    getDocument.mockImplementationOnce(() => {
      throw refused;
    });
    const first = view(300);
    expect(await first.end).toBe(refused);
    const second = view(400);
    await turns();
    opened[0]?.draw();
    expect(await second.end).toEqual(done);
  });

  // A worker that has died or hangs answers nothing, so its document's destroy() never settles.
  describe("gives letting go five seconds, then takes a new worker", () => {
    beforeEach(() => {
      vi.useFakeTimers();
    });
    afterEach(() => {
      vi.useRealTimers();
    });
    const pass = (ms: number) => vi.advanceTimersByTimeAsync(ms);
    const terminated = () =>
      (workers as FakeWorker[]).map((each) => each.terminate.mock.calls.length);

    it("after a drawing's end", async () => {
      const first = view(300);
      await pass(0);
      opened[0]!.draw();
      expect(await first.end).toEqual(done);
      const second = view(400);
      await pass(4_999);
      expect(opened).toHaveLength(1);
      expect(terminated()).toEqual([0]);
      await pass(1);
      expect(opened).toHaveLength(2);
      expect(terminated()).toEqual([1, 0]);
      expect(GlobalWorkerOptions.workerPort).toBe(workers[1]);
      opened[1]!.draw();
      expect(await second.end).toEqual(done);
    });

    it("after a drawing is stopped while its document loads and never ends", async () => {
      getDocument.mockImplementationOnce(() => pdfjs(undefined, true));
      const first = view(300);
      await pass(0);
      first.stop();
      const second = view(400);
      await pass(5_000);
      expect(opened).toHaveLength(2);
      expect(terminated()).toEqual([1, 0]);
      opened[1]!.draw();
      expect(await second.end).toEqual(done);
    });

    it("once, from the stop, when the drawing ends after it", async () => {
      const first = view(300);
      await pass(0);
      first.stop();
      await first.end;
      const second = view(400);
      await pass(5_000);
      expect(opened).toHaveLength(2);
      opened[1]!.draw();
      expect(await second.end).toEqual(done);
      opened[1]!.gone();
      await pass(60_000);
      expect(terminated()).toEqual([1, 0]);
    });

    it("but keeps the worker when it lets go just in time", async () => {
      const first = view(300);
      await pass(0);
      opened[0]!.draw();
      await first.end;
      const second = view(400);
      await pass(4_999);
      opened[0]!.gone();
      await pass(0);
      expect(opened).toHaveLength(2);
      await pass(60_000);
      opened[1]!.draw();
      expect(await second.end).toEqual(done);
      expect(terminated()).toEqual([0]);
    });

    it("and the old one answering late changes nothing for the new one", async () => {
      const first = view(300);
      await pass(0);
      opened[0]!.draw();
      await first.end;
      const second = view(400);
      await pass(5_000);
      opened[0]!.gone();
      await pass(0);
      opened[1]!.draw();
      expect(await second.end).toEqual(done);
      opened[1]!.gone();
      const third = view(500);
      await pass(0);
      opened[2]!.draw();
      expect(await third.end).toEqual(done);
      expect(terminated()).toEqual([1, 0]);
    });

    it("but never limits the drawing itself", async () => {
      const first = view(300);
      await pass(600_000);
      opened[0]!.draw();
      expect(await first.end).toEqual(done);
      expect(terminated()).toEqual([0]);
    });
  });
});
