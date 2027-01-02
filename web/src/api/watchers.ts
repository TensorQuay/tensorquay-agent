import { parseApi } from "../protocol/validate";

import type { ApiClient } from "./client";

/*
 * The task's watchers, read only once it has had one (use-watchers): their validators load with that first read, off the
 * page's first scripts (WEB-U-472, WEB-U-014's headroom).
 */
const validators = () => import("../protocol/generated/validators.watchers");

/** The watchers running in the task's sandbox, oldest first (ADR-0042). */
export async function watchers(
  client: ApiClient,
  id: string,
  signal?: AbortSignal,
) {
  await validators();
  return client.request("watchers", (value) => parseApi(value, "Watchers"), {
    parameters: { id },
    signal,
  });
}
