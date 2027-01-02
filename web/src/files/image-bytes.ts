import { useQuery } from "@tanstack/react-query";

import { api } from "../api/client";
import { fileBlob } from "../api/file-bytes";

import { filesRetry } from "./file-errors";
import { readFor } from "./page-asks";
import { useOpened } from "./use-opened";

/** An image larger than this isn't fetched to be drawn: the Files panel's preview and a sent message's picture. */
export const MAX_IMAGE_BYTES = 10 * 1024 * 1024;

/**
 * A workspace image's bytes for the Files panel's preview, read once per version (its etag): never before its size is
 * known, nor above MAX_IMAGE_BYTES. What the page shows by itself is held smaller (picture-copy.ts).
 */
export function useImageBytes(
  conversationId: string,
  path: string,
  file: { size: number; etag: string } | undefined,
) {
  const queryKey = ["file-image", conversationId, path, file?.etag];
  const enabled = file !== undefined && file.size <= MAX_IMAGE_BYTES;
  useOpened(queryKey, enabled);
  return useQuery({
    queryKey,
    queryFn: async ({ signal }) =>
      (
        await readFor(queryKey, signal, (ifAwake) =>
          fileBlob(api, conversationId, path, signal, ifAwake),
        )
      ).arrayBuffer(),
    enabled,
    // A version's bytes never change: neither showing the page again nor the window's focus reads them again.
    staleTime: Infinity,
    ...filesRetry,
  });
}
