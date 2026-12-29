"use client";

import { useRef } from "react";

import { ApiError } from "../api/error";

import { sendFile, useAttachments } from "./use-attachments";

/** New task's files: held until its task exists. Apart from a task's own, whose page never needs this (WEB-U-877). */
export function useHeldAttachments(upload = sendFile, limit?: number) {
  const attachments = useAttachments(null, upload, limit);
  const { change } = attachments;
  /** The workspace each held file went into. */
  const places = useRef(new Map<string, string>());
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
    for (const item of attachments.items) {
      const file = attachments.fileOf(item.key);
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
  return { ...attachments, uploadHeld };
}
