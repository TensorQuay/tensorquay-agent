import type { ApiClient } from "./client";
import { pathFor } from "./operations";

/*
 * What a preview draws itself: a file's bytes, a screenshot's, and a page's address. Only the panels' views ask for them,
 * and those load on demand, so this stays off a task page's first load (WEB-U-014).
 */

function bytes(value: unknown): Blob {
  // Checked by shape: a Blob from another realm (the fetch implementation's) is still the file's bytes.
  if (
    typeof value !== "object" ||
    value === null ||
    typeof (value as Blob).arrayBuffer !== "function"
  )
    // copy-lint: not user copy (internal diagnostic)
    throw new Error("Expected the file's bytes");
  return value as Blob;
}

const fileQuery = (path: string, ifAwake: boolean) =>
  new URLSearchParams(ifAwake ? { path, if_awake: "true" } : { path });

/**
 * A file's bytes, for a preview the browser draws itself (an image); downloads use downloadUrl. `ifAwake`: only while that
 * starts no sandbox (GW-I-598).
 */
export function fileBlob(
  client: ApiClient,
  id: string,
  path: string,
  signal?: AbortSignal,
  ifAwake = false,
) {
  return client.request("fileDownload", bytes, {
    parameters: { id },
    query: fileQuery(path, ifAwake),
    read: "blob",
    signal,
  });
}

/**
 * A desktop step's screenshot, as bytes (ADR-0039 §9): screenshots are served no-store, so the replay keeps the one it
 * fetches ahead in memory itself (WEB-U-268).
 */
export function screenshotBlob(
  client: ApiClient,
  id: string,
  screenshot: string,
  signal?: AbortSignal,
) {
  return client.request("screenshot", bytes, {
    parameters: { id, screenshot },
    read: "blob",
    signal,
  });
}

/**
 * An HTML page for the panel's frame; the gateway sandboxes it by its headers. `ifAwake`: only while that starts no
 * sandbox (GW-I-660).
 */
export const viewUrl = (id: string, path: string, ifAwake = false) =>
  pathFor("fileView", { id }, fileQuery(path, ifAwake));
