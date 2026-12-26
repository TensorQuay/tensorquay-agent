"use client";

import { useEffect, useLayoutEffect, useRef, useState } from "react";

import { ApiError } from "../api/error";
import type { uploadFile } from "../api/upload";

/** The uploader, loaded with the first file a person adds, off a task page's first scripts (WEB-U-473). */
const sendFile: typeof uploadFile = async (...args) =>
  (await import("../api/upload")).uploadFile(...args);

/**
 * The gateway's default per-file limit, used until the signed-in account's own arrives (GW-I-142);
 * the gateway still answers upload_too_large for anything larger.
 */
export const MAX_FILE_BYTES = 25 * 1024 * 1024;
export const MAX_ATTACHMENTS = 32;

export type Attachment = {
  key: string;
  name: string;
  size: number;
  /** "held": chosen on New task, waiting for the task to exist (uploadHeld). */
  status: "held" | "uploading" | "done" | "failed";
  loaded: number;
  path: string | null;
  /** A gateway error code, or `too_large` when the file was refused before uploading. */
  error: string | null;
  /** An image's own pixels for its chip's thumbnail (an object URL), freed when the chip goes. */
  preview: string | null;
  /**
   * Already in the workspace's uploads, taken back from a waiting message put in the box to edit (WEB-U-647): its
   * size isn't known here, so its chip names none.
   */
  adopted?: true;
};

/** An object URL for an image's thumbnail; none for other files, or where the browser can't make one. */
function previewOf(file: File): string | null {
  if (!file.type.startsWith("image/")) return null;
  if (typeof URL.createObjectURL !== "function") return null;
  return URL.createObjectURL(file);
}
function freePreview(url: string | null) {
  if (url && typeof URL.revokeObjectURL === "function")
    URL.revokeObjectURL(url);
}

export type Attachments = ReturnType<typeof useAttachments>;

/**
 * Uploads chosen files into the task's workspace one at a time, in the order they were added: the gateway numbers a
 * repeated name as uploads arrive, so this keeps "name-2" on the file attached second. A message names only finished
 * uploads.
 */
export function useAttachments(
  /** The task to upload into; null on New task, where files are held until uploadHeld names the new task. */
  conversationId: string | null,
  upload: typeof uploadFile = sendFile,
  /** The installation's per-file limit, from the signed-in account (`limits.upload_bytes`). */
  limit = MAX_FILE_BYTES,
) {
  const [items, setItems] = useState<Attachment[]>([]);
  // The chips as last rendered, and as adopt left them, so two adopts in one event don't add a path twice.
  const itemsNow = useRef<Attachment[]>(items);
  useLayoutEffect(() => {
    itemsNow.current = items;
  }, [items]);
  const [refused, setRefused] = useState(0);
  const count = useRef(0);
  const serial = useRef(0);
  const queue = useRef<{ key: string; file: File }[]>([]);
  /** The files themselves, until they are cleared: another task's workspace needs them again (WEB-U-802). */
  const held = useRef(new Map<string, File>());
  /** The workspace each held file went into. */
  const places = useRef(new Map<string, string>());
  const running = useRef<{ key: string; controller: AbortController } | null>(
    null,
  );
  const previews = useRef(new Map<string, string>());
  useEffect(
    () => () => {
      queue.current = [];
      running.current?.controller.abort();
      previews.current.forEach(freePreview);
      previews.current.clear();
    },
    [],
  );
  const change = (key: string, patch: Partial<Attachment>) =>
    setItems((previous) =>
      previous.map((item) => (item.key === key ? { ...item, ...patch } : item)),
    );
  function next() {
    const waiting = running.current ? undefined : queue.current.shift();
    if (waiting) start(waiting.key, waiting.file);
  }
  function start(key: string, file: File) {
    const controller = new AbortController();
    running.current = { key, controller };
    if (conversationId === null) return;
    upload(conversationId, file, {
      signal: controller.signal,
      onProgress: (loaded) => change(key, { loaded }),
    })
      .then((stored) =>
        change(key, {
          status: "done",
          name: stored.name,
          size: stored.size,
          loaded: stored.size,
          path: stored.path,
        }),
      )
      .catch((error: unknown) => {
        if (controller.signal.aborted) return;
        change(key, {
          status: "failed",
          error: error instanceof ApiError ? error.code : "network",
        });
      })
      .finally(() => {
        if (running.current?.key !== key) return;
        running.current = null;
        next();
      });
  }
  function add(files: readonly File[]) {
    const room = Math.max(0, MAX_ATTACHMENTS - count.current);
    const taken = files.slice(0, room);
    setRefused(files.length - taken.length);
    count.current += taken.length;
    const added = taken.map((file): Attachment => {
      const tooLarge = file.size > limit;
      return {
        key: `attachment-${++serial.current}`,
        name: file.name,
        size: file.size,
        status: tooLarge
          ? "failed"
          : conversationId === null
            ? "held"
            : "uploading",
        loaded: 0,
        path: null,
        error: tooLarge ? "too_large" : null,
        preview: previewOf(file),
      };
    });
    added.forEach((item) => {
      if (item.preview) previews.current.set(item.key, item.preview);
    });
    setItems((previous) => [...previous, ...added]);
    taken.forEach((file, index) => {
      const item = added[index];
      if (item?.status === "uploading")
        queue.current.push({ key: item.key, file });
      if (item?.status === "held") held.current.set(item.key, file);
    });
    next();
  }
  /**
   * Takes back files a waiting message carries, already uploaded (WEB-U-647): done chips by their paths, in order, each
   * once, within the limit as added files are. Nothing is uploaded again.
   */
  function adopt(paths: readonly string[]) {
    const known = new Set(
      itemsNow.current.flatMap((item) => (item.path ? [item.path] : [])),
    );
    const fresh = paths.filter(
      (path, index) => !known.has(path) && paths.indexOf(path) === index,
    );
    const room = Math.max(0, MAX_ATTACHMENTS - count.current);
    const taken = fresh.slice(0, room);
    setRefused(fresh.length - taken.length);
    count.current += taken.length;
    const added = taken.map((path): Attachment => ({
      key: `attachment-${++serial.current}`,
      name: path.slice(path.lastIndexOf("/") + 1) || path,
      size: 0,
      status: "done",
      loaded: 0,
      path,
      error: null,
      preview: null,
      adopted: true,
    }));
    itemsNow.current = [...itemsNow.current, ...added];
    setItems((previous) => [...previous, ...added]);
  }
  function remove(key: string) {
    held.current.delete(key);
    freePreview(previews.current.get(key) ?? null);
    previews.current.delete(key);
    queue.current = queue.current.filter((waiting) => waiting.key !== key);
    if (running.current?.key === key) {
      running.current.controller.abort();
      running.current = null;
      next();
    }
    count.current = Math.max(0, count.current - 1);
    setRefused(0);
    setItems((previous) => previous.filter((item) => item.key !== key));
  }
  function clear() {
    held.current.clear();
    previews.current.forEach(freePreview);
    previews.current.clear();
    queue.current = [];
    count.current = 0;
    setRefused(0);
    setItems([]);
  }
  /**
   * Uploads the held files, in the order they were added, to the task that now exists; answers every uploaded path,
   * or null when one failed (it shows as failed, and the others stay uploaded for a retry). A message sent again to
   * another task takes them there too, unless both work in one workspace.
   */
  async function uploadHeld(
    id: string,
    workspace = id,
  ): Promise<string[] | null> {
    const paths: string[] = [];
    let failed = false;
    for (const item of items) {
      const file = held.current.get(item.key);
      if (
        item.status === "done" &&
        item.path &&
        (!file || places.current.get(item.key) === workspace)
      ) {
        paths.push(item.path);
        continue;
      }
      if (!file) continue;
      change(item.key, { status: "uploading", loaded: 0, error: null });
      try {
        const stored = await upload(id, file, {
          onProgress: (loaded) => change(item.key, { loaded }),
        });
        places.current.set(item.key, workspace);
        change(item.key, {
          status: "done",
          name: stored.name,
          size: stored.size,
          loaded: stored.size,
          path: stored.path,
        });
        paths.push(stored.path);
      } catch (error) {
        failed = true;
        change(item.key, {
          status: "failed",
          error: error instanceof ApiError ? error.code : "network",
        });
      }
    }
    return failed ? null : paths;
  }
  return {
    items,
    limit,
    refused,
    add,
    adopt,
    remove,
    clear,
    uploadHeld,
    paths: items.flatMap((item) =>
      item.status === "done" && item.path ? [item.path] : [],
    ),
    uploading: items.some((item) => item.status === "uploading"),
    failed: items.some((item) => item.status === "failed"),
  };
}
