import {
  useQuery,
  useQueryClient,
  type QueryClient,
} from "@tanstack/react-query";

import { api } from "../api/client";
import { ApiError } from "../api/error";
import { fileBlob } from "../api/file-bytes";

import { filesRetry } from "./file-errors";
import { extension } from "./file-kind";
import { MAX_IMAGE_BYTES } from "./image-bytes";
import { readFor } from "./page-asks";
import type { CopyAsked, CopyMade } from "./picture-copy.worker";

/*
 * What an answer holds of its pictures (WEB-U-890). A long task shows hundreds of screenshots, each read whole to fill a
 * frame of a few hundred pixels: kept as they are, they come to hundreds of megabytes, and a phone ends the tab. So the
 * read itself makes a small copy and gives only that to the page: whatever a component was once given, React and the
 * query keep. It isn't read again for the answer: a task that has gone to rest meanwhile keeps its pictures.
 */

/** The largest frame of an answer's or a message's picture (markdown.css, files.css), at any width of the page. */
const FRAME = { width: 360, height: 270 };
/** Copied for a phone's screen at least, and for a denser one still: the page can move to it, or be zoomed. */
const DENSITY = 3;
/**
 * A picture no copy stands for keeps its bytes: one that moves or is drawn from lines, and one whose copy couldn't be
 * made. All of them together, up to this many in one task's page.
 */
export const MAX_KEPT_BYTES = 96 * 1024 * 1024;

/** What the page draws: a small copy, or the picture's own bytes where none can stand for it (`whole`). */
type Held = { data: Blob | ArrayBuffer; whole: number };
/** As much of a file's start as says whether it moves. */
const START = 256 * 1024;

/** The letters at `at`, as a file's parts are named. */
const letters = (bytes: Uint8Array, at: number) =>
  String.fromCharCode(...bytes.subarray(at, at + 4));

/** Whether a picture moves, or is drawn from lines: a copy would stand still, or lose its sharpness. */
export function keepsItsBytes(path: string, data: ArrayBuffer): boolean {
  const kind = extension(path);
  if (kind === "gif" || kind === "svg") return true;
  const bytes = new Uint8Array(data);
  if (letters(bytes, 0) === "RIFF" && letters(bytes, 12) === "VP8X")
    return ((bytes[20] ?? 0) & 2) !== 0;
  // A PNG says that it moves (acTL) before its first picture.
  if (letters(bytes, 1).startsWith("PNG")) {
    const view = new DataView(data);
    for (let at = 8; at + 8 <= data.byteLength;) {
      const part = letters(bytes, at + 4);
      if (part === "acTL") return true;
      if (part === "IDAT") return false;
      at += 12 + view.getUint32(at);
    }
  }
  return false;
}

/** How long one picture's copy may take: a worker that has died never answers, and the picture then shows as it is. */
export const COPY_MS = 20_000;

type Job = { asked: CopyAsked; done: (copy: Blob | null) => void };
let worker: Worker | undefined;
let asked = 0;
/** One picture at a time is with the worker: its limit is for its own copy, and only it is lost with a worker. */
let current: (Job & { limit?: ReturnType<typeof setTimeout> }) | undefined;
const queue: Job[] = [];
/** Pictures in a row that got no answer at all: after so many this page asks no worker, or each would wait its limit. */
let unanswered = 0;
const MOST_UNANSWERED = 2;

/** Ends the picture that is with the worker, and hands it the next one. */
function finish(copy: Blob | null) {
  clearTimeout(current?.limit);
  const job = current;
  current = undefined;
  job?.done(copy);
  next();
}

/** Lets the worker go, also one that couldn't start: its picture goes without a copy, the next one asks a new worker. */
function giveUp() {
  worker?.terminate();
  worker = undefined;
  finish(null);
}

function startWorker(): Worker {
  const started = new Worker(
    new URL("./picture-copy.worker.ts", import.meta.url),
    { type: "module" },
  );
  started.onmessage = ({ data }: MessageEvent<CopyMade>) => {
    if (data.id !== current?.asked.id) return;
    unanswered = 0;
    finish(data.copy);
  };
  started.onerror = () => {
    if (started === worker) giveUp();
  };
  return started;
}

function next() {
  if (current) return;
  current = queue.shift();
  if (!current) return;
  if (unanswered >= MOST_UNANSWERED) {
    finish(null);
    return;
  }
  current.limit = setTimeout(() => {
    unanswered += 1;
    giveUp();
  }, COPY_MS);
  try {
    worker ??= startWorker();
    worker.postMessage(current.asked);
  } catch {
    // The browser starts none for this page.
    giveUp();
  }
}

/** A picture's small copy, made away from the page's thread; null where there is none. */
function smallCopy(picture: Blob): Promise<Blob | null> {
  if (typeof Worker === "undefined") return Promise.resolve(null);
  const density = Math.max(DENSITY, window.devicePixelRatio);
  const box = {
    width: FRAME.width * density,
    height: FRAME.height * density,
  };
  return new Promise((done) => {
    queue.push({ asked: { id: ++asked, picture, box }, done });
    next();
  });
}

/** How many bytes this task's pictures keep whole. */
const keptWhole = (cache: QueryClient, conversationId: string) =>
  cache
    .getQueriesData<Held>({ queryKey: ["picture", conversationId] })
    .reduce((sum, [, held]) => sum + (held?.whole ?? 0), 0);

/** A picture that can't be held any more: its card, with its size, stands instead. */
const TOO_MANY = "too_many_pictures";

/**
 * A picture the page shows by itself, of a file whose size is known: read once per version, and only while that wakes no
 * sandbox (GW-I-598).
 */
export function usePicture(
  conversationId: string,
  path: string,
  file: { size: number; etag: string } | undefined,
) {
  const cache = useQueryClient();
  const queryKey = ["picture", conversationId, path, file?.etag];
  const { data, error } = useQuery({
    queryKey,
    queryFn: async ({ signal }): Promise<Held> => {
      const read = await readFor(queryKey, signal, (ifAwake) =>
        fileBlob(api, conversationId, path, signal, ifAwake),
      );
      const start = await read.slice(0, START).arrayBuffer();
      const copy = keepsItsBytes(path, start) ? null : await smallCopy(read);
      if (copy) return { data: copy, whole: 0 };
      const bytes = await read.arrayBuffer();
      if (keptWhole(cache, conversationId) + read.size > MAX_KEPT_BYTES)
        throw new ApiError(413, TOO_MANY, "");
      const held = { data: bytes, whole: read.size };
      // Counted at once: another one may be waiting for its turn.
      cache.setQueryData<Held>(queryKey, held);
      return held;
    },
    enabled: file !== undefined && file.size <= MAX_IMAGE_BYTES,
    // A version never changes: neither showing the page again nor the window's focus reads it again.
    staleTime: Infinity,
    ...filesRetry,
  });
  return { data: data?.data, error: data ? null : error };
}
