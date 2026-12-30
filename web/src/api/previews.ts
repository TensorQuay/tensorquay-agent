import { parseApi } from "../protocol/validate";

import type { ApiClient } from "./client";
import "../protocol/generated/validators.previews";

/*
 * The files panel's previews: a file's text, a changed file's diff and a spreadsheet's sheet. Only the panel asks for
 * them, and it loads on demand, so their validators live here, off a task page's first load (WEB-U-014).
 */

/**
 * A short-lived pass that serves a task's folder as a site (WEB-U-470): its `url` frames the folder's pages with their
 * own files, outside hosts as the network setting allows. Only the panel's page preview asks for one, so its validator
 * lives here with the other previews', off a task page's first load.
 */
export function mintSitePass(
  client: ApiClient,
  id: string,
  folder: string,
  signal?: AbortSignal,
  ifAwake = false,
) {
  return client.request(
    "mintSitePass",
    (value) => parseApi(value, "SitePass"),
    {
      parameters: { id },
      body: JSON.stringify(ifAwake ? { folder, if_awake: true } : { folder }),
      signal,
    },
  );
}

/**
 * Whether a site's address still shows its page. "gone": the server no longer knows it, as its pass ended unused or the
 * server was restarted (WEB-U-860). "resting": the task's sandbox is at rest, and no file of a preview starts it
 * (GW-I-675). No answer, or any other one, says nothing about the pass. The page itself isn't sent again.
 */
export async function siteState(
  url: string,
): Promise<"there" | "gone" | "resting"> {
  try {
    const { status } = await fetch(url, { method: "HEAD", cache: "no-store" });
    return status === 404 ? "gone" : status === 409 ? "resting" : "there";
  } catch {
    return "there";
  }
}

/** `ifAwake`: only while that starts no sandbox (GW-I-598), for a file the page shows by itself. */
export function fileContent(
  client: ApiClient,
  id: string,
  path: string,
  signal?: AbortSignal,
  ifAwake = false,
) {
  return client.request(
    "fileContent",
    (value) => parseApi(value, "FileContent"),
    {
      parameters: { id },
      query: new URLSearchParams(
        ifAwake ? { path, if_awake: "true" } : { path },
      ),
      signal,
    },
  );
}

/** One changed file of a run as a unified diff. */
export function runChangeDiff(
  client: ApiClient,
  id: string,
  run_id: string,
  path: string,
  signal?: AbortSignal,
  ifAwake = false,
) {
  return client.request(
    "runChangeDiff",
    (value) => parseApi(value, "FileDiff"),
    {
      parameters: { id, run_id },
      query: new URLSearchParams(
        ifAwake ? { path, if_awake: "true" } : { path },
      ),
      signal,
    },
  );
}

/**
 * One sheet of a spreadsheet as display text; the first sheet when none is named. `ifAwake`: only while that starts no
 * sandbox (GW-I-660).
 */
export function fileSheet(
  client: ApiClient,
  id: string,
  path: string,
  sheet?: string,
  signal?: AbortSignal,
  ifAwake = false,
) {
  const query = new URLSearchParams({ path });
  if (sheet !== undefined) query.set("sheet", sheet);
  if (ifAwake) query.set("if_awake", "true");
  return client.request(
    "fileSheet",
    (value) => parseApi(value, "SheetPreview"),
    { parameters: { id }, query, signal },
  );
}
