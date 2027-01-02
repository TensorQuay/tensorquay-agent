import { parseApi } from "../protocol/validate";

import type { ApiClient } from "./client";

/*
 * One workspace (the workspaces page, a team's lead page): read and changed only there, so its validators load with
 * the first such request, off a task page's first scripts (WEB-U-472, WEB-U-014's headroom).
 */
const validators = () => import("../protocol/generated/validators.workspace");

export async function workspace(
  client: ApiClient,
  id: string,
  signal?: AbortSignal,
) {
  await validators();
  return client.request("workspace", (value) => parseApi(value, "Workspace"), {
    parameters: { id },
    signal,
  });
}
