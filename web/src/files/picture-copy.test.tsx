import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { render, screen, waitFor } from "@testing-library/react";
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

import { conversationId } from "../test/frames";

import { MAX_IMAGE_BYTES } from "./image-bytes";
import { COPY_MS, keepsItsBytes, MAX_KEPT_BYTES } from "./picture-copy";
import { smallCopy, type CopyAsked } from "./picture-copy.worker";
import { SentAttachments } from "./SentAttachments";

// WEB-U-890: a long task's pictures were held whole, hundreds of megabytes of screenshots for frames of a few hundred
// pixels. The page is given a small copy of each, and what has none is bounded.

const MB = 1024 * 1024;
const png = (...parts: string[]) => {
  const bytes = [137, 80, 78, 71, 13, 10, 26, 10];
  for (const part of parts)
    bytes.push(0, 0, 0, 0, ...new TextEncoder().encode(part), 0, 0, 0, 0);
  return new Uint8Array(bytes);
};
const webp = (flags: number) =>
  new Uint8Array([
    ...new TextEncoder().encode("RIFF    WEBPVP8X    "),
    ...[flags, 0, 0, 0],
  ]);

it.each([
  ["a.gif", new Uint8Array([71, 73, 70]), true],
  ["a.svg", new Uint8Array([60]), true],
  ["still.png", png("IHDR", "IDAT", "acTL"), false],
  ["moving.png", png("IHDR", "acTL", "IDAT"), true],
  ["still.webp", webp(0x10), false],
  ["moving.webp", webp(0x12), true],
  ["photo.jpg", new Uint8Array([255, 216, 255]), false],
  ["empty.png", new Uint8Array(), false],
  ["cut.png", png("IHDR").subarray(0, 18), false],
])("WEB-U-890 %s keeps its own bytes: %#", (path, bytes, keeps) => {
  expect(keepsItsBytes(path, bytes.slice().buffer)).toBe(keeps);
});

/** The page's worker, doing the real one's work here; `works` says how it fares. */
let works:
  "well" | "can't start" | "isn't allowed" | "never answers" | "one is stuck" =
  "well";
const workers = vi.fn();
/** How many pictures the workers were given at one time, at the most. */
let atOnce = 0;
let given = 0;
class Copier {
  onmessage: ((event: { data: unknown }) => void) | null = null;
  onerror: (() => void) | null = null;
  terminate = vi.fn();
  constructor() {
    if (works === "isn't allowed")
      throw new DOMException("no worker", "SecurityError");
    workers();
    given = 0;
  }
  postMessage({ id, ...asked }: CopyAsked) {
    atOnce = Math.max(atOnce, ++given);
    if (works === "one is stuck") {
      works = "well";
      return;
    }
    if (works === "can't start") queueMicrotask(() => this.onerror?.());
    if (works === "well")
      void smallCopy(asked).then((copy) => {
        given -= 1;
        this.onmessage?.({ data: { id, copy } });
      });
  }
}

describe("WEB-U-890 what a page holds of its pictures", () => {
  const fetch = vi.fn();
  let client: QueryClient;
  let size = MB;
  let body: Uint8Array<ArrayBuffer> = new Uint8Array();
  /** What the browser gives for a copy; null where it can't make one. */
  let copied: Blob | null = null;
  let natural: [number, number] = [1280, 800];
  const sizes: unknown[] = [];
  const closed = vi.fn();
  const bitmap = vi.fn();
  let made = 0;
  beforeEach(() => {
    size = MB;
    body = new Uint8Array(MB);
    copied = new Blob([new Uint8Array(50_000)], { type: "image/webp" });
    natural = [1280, 800];
    sizes.length = 0;
    closed.mockClear();
    client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
    fetch.mockReset();
    fetch.mockImplementation((input: unknown) => {
      const url = new URL(String(input), "http://localhost");
      const path = url.searchParams.get("path") ?? "";
      return Promise.resolve(
        url.pathname.endsWith("/files/content")
          ? Response.json({
              path,
              size,
              modified_at: "2026-11-09T07:00:00Z",
              etag: `"${path}"`,
              binary: true,
              truncated: false,
              text: null,
            })
          : new Response(body),
      );
    });
    vi.stubGlobal("fetch", fetch);
    bitmap.mockReset();
    bitmap.mockImplementation((_: unknown, options?: ImageBitmapOptions) => {
      if (options) sizes.push([options.resizeWidth, options.resizeHeight]);
      return Promise.resolve({
        width: natural[0],
        height: natural[1],
        close: closed,
      });
    });
    vi.stubGlobal("createImageBitmap", bitmap);
    made = 0;
    Object.assign(URL, {
      createObjectURL: vi.fn((blob: Blob) => `blob:${++made}/${blob.size}`),
      revokeObjectURL: vi.fn(),
    });
    works = "well";
    workers.mockClear();
    vi.stubGlobal("Worker", Copier);
    vi.stubGlobal(
      "OffscreenCanvas",
      class {
        getContext = () => ({ drawImage: vi.fn() });
        convertToBlob = ({ type }: { type: string }) => {
          expect(type).toBe("image/webp");
          return copied
            ? Promise.resolve(copied)
            : Promise.reject(new DOMException("no copy", "EncodingError"));
        };
      },
    );
  });
  afterEach(() => {
    client.clear();
    vi.unstubAllGlobals();
    vi.restoreAllMocks();
  });
  const show = (...paths: string[]) =>
    render(
      <QueryClientProvider client={client}>
        <SentAttachments
          paths={paths}
          conversationId={conversationId}
          onOpenFile={vi.fn()}
        />
      </QueryClientProvider>,
    );
  const picture = async (name: string) => {
    await waitFor(() =>
      expect(screen.getByRole("img", { name })).toHaveAttribute("src"),
    );
    return screen.getByRole<HTMLImageElement>("img", { name }).src;
  };
  /** The bytes of every picture the page was given: what it was once given, it keeps. */
  const held = () =>
    client
      .getQueryCache()
      .getAll()
      .map(({ state }) => (state.data as { data?: unknown } | undefined)?.data)
      .reduce<number>(
        (sum, data) =>
          sum +
          (data instanceof Blob
            ? data.size
            : data instanceof ArrayBuffer
              ? data.byteLength
              : 0),
        0,
      );
  const reads = () =>
    fetch.mock.calls.filter(([input]) => String(input).includes("/download"))
      .length;

  it("gives the page a small copy, never the picture's own bytes, and reads it once", async () => {
    const view = show("uploads/screen.png");
    expect(await picture("screen.png")).toContain("/50000");
    expect(held()).toBe(50_000);
    expect(made).toBe(1);
    // As large as the largest frame on a dense screen shows it, not as today's window does.
    expect(sizes).toEqual([[1080, 675]]);
    expect(closed).toHaveBeenCalledTimes(2);
    // Shown again later, also by a task that sleeps by then: the copy is there.
    view.unmount();
    show("uploads/screen.png");
    expect(await picture("screen.png")).toContain("/50000");
    expect(reads()).toBe(1);
  });

  it("makes no small picture larger", async () => {
    natural = [200, 100];
    show("uploads/screen.png");
    await picture("screen.png");
    expect(sizes).toEqual([[200, 100]]);
  });

  it.each([
    ["the browser gives no copy", () => (copied = null)],
    ["the copy is no smaller", () => (copied = new Blob([body, body]))],
    ["the browser gives an empty one", () => (copied = new Blob([]))],
    [
      "the browser can't read it so",
      () =>
        bitmap.mockImplementation(() =>
          Promise.reject(new DOMException("unreadable", "InvalidStateError")),
        ),
    ],
  ])("shows the picture itself where %s", async (_, make) => {
    make();
    show("uploads/screen.png");
    expect(await picture("screen.png")).toContain(`/${MB}`);
    expect(held()).toBe(MB);
  });

  it("makes the copies away from the page's own thread, all by one worker", async () => {
    // A worker of its own for this test, whatever the others left.
    works = "can't start";
    show("uploads/first.png");
    await picture("first.png");
    works = "well";
    workers.mockClear();
    show("uploads/a.png", "uploads/b.png");
    expect(await picture("a.png")).toContain("/50000");
    expect(await picture("b.png")).toContain("/50000");
    expect(workers).toHaveBeenCalledTimes(1);
  });

  it("shows the picture itself where the worker can't start, and asks a new one for the next", async () => {
    works = "can't start";
    show("uploads/screen.png");
    expect(await picture("screen.png")).toContain(`/${MB}`);
    works = "well";
    show("uploads/next.png");
    expect(await picture("next.png")).toContain("/50000");
  });

  it("shows the picture itself where the worker never answers", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      works = "never answers";
      show("uploads/screen.png");
      await waitFor(() => expect(reads()).toBe(1));
      await vi.advanceTimersByTimeAsync(COPY_MS + 100);
      expect(await picture("screen.png")).toContain(`/${MB}`);
    } finally {
      vi.useRealTimers();
    }
  });

  it("gives up only the picture that takes too long: a new worker copies the others", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      // An answer, then a worker of its own for this test, whatever the others left.
      show("uploads/answered.png");
      await picture("answered.png");
      works = "can't start";
      show("uploads/first.png");
      await picture("first.png");
      workers.mockClear();
      atOnce = 0;
      works = "one is stuck";
      const names = ["a.png", "b.png", "c.png", "d.png"];
      show(...names.map((name) => `uploads/${name}`));
      await waitFor(() => expect(reads()).toBe(6));
      await vi.advanceTimersByTimeAsync(COPY_MS + 100);
      const shown = [];
      for (const name of names) shown.push(await picture(name));
      expect(shown.filter((src) => src.endsWith(`/${MB}`))).toHaveLength(1);
      expect(shown.filter((src) => src.endsWith("/50000"))).toHaveLength(3);
      expect(workers).toHaveBeenCalledTimes(2);
      // One at a time: a picture's limit is for its own copy, not for those before it.
      expect(atOnce).toBe(1);
    } finally {
      vi.useRealTimers();
    }
  });

  it("shows every picture itself where the page may start no worker", async () => {
    works = "can't start";
    show("uploads/first.png");
    await picture("first.png");
    works = "isn't allowed";
    show("uploads/a.png", "uploads/b.png");
    expect(await picture("a.png")).toContain(`/${MB}`);
    expect(await picture("b.png")).toContain(`/${MB}`);
  });

  it("shows the picture itself where the browser has no workers", async () => {
    vi.stubGlobal("Worker", undefined);
    show("uploads/screen.png");
    expect(await picture("screen.png")).toContain(`/${MB}`);
  });

  it.each([
    ["pictures that move", "gif"],
    ["still pictures without a copy", "png"],
  ])(
    "holds at most 96 MB of %s; a further one is its file, not read again",
    async (_, kind) => {
      size = MAX_IMAGE_BYTES;
      body = new Uint8Array(MAX_IMAGE_BYTES);
      copied = null;
      const names = Array.from(
        { length: 11 },
        (_, at) => `uploads/${at}.${kind}`,
      );
      show(...names);
      await waitFor(() =>
        expect(document.querySelectorAll("img[src]")).toHaveLength(9),
      );
      expect(document.querySelectorAll(".attachment-chip")).toHaveLength(2);
      expect(held()).toBeLessThanOrEqual(MAX_KEPT_BYTES);
      expect(bitmap).toHaveBeenCalledTimes(
        kind === "gif" ? 0 : names.length * 2,
      );
      expect(reads()).toBe(11);
    },
  );

  // The last one here: this page asks no worker any more.
  it("asks no worker any more once two pictures in a row got no answer at all", async () => {
    vi.useFakeTimers({ shouldAdvanceTime: true });
    try {
      show("uploads/answered.png");
      await picture("answered.png");
      works = "can't start";
      show("uploads/first.png");
      await picture("first.png");
      workers.mockClear();
      works = "never answers";
      const names = ["a.png", "b.png", "c.png", "d.png"];
      show(...names.map((name) => `uploads/${name}`));
      await waitFor(() => expect(reads()).toBe(6));
      await vi.advanceTimersByTimeAsync(2 * COPY_MS + 200);
      for (const name of names) expect(await picture(name)).toContain(`/${MB}`);
      expect(workers).toHaveBeenCalledTimes(2);
      works = "well";
      show("uploads/later.png");
      expect(await picture("later.png")).toContain(`/${MB}`);
      expect(workers).toHaveBeenCalledTimes(2);
    } finally {
      vi.useRealTimers();
    }
  });
});
