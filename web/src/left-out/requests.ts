import { api } from "../api/client";
import type { Endpoint } from "../api/operations";
import "../protocol/generated/validators.left-out";
import { parseApi } from "../protocol/validate";

import { backFrom } from "./decisions";
import type { Seen } from "./go-back";
import { leftOutOperations } from "./operations";

const endpoint = (name: keyof typeof leftOutOperations): Endpoint => ({
  name,
  ...leftOutOperations[name],
});

/** How many files changed since the message at `from` went out; null when nobody recorded them then. */
export const filesChanged = (id: string, from: number, signal: AbortSignal) =>
  api.request(
    endpoint("previewLeaveOut"),
    (value) => parseApi(value, "WouldLeaveOut").files_changed,
    {
      parameters: { id },
      query: new URLSearchParams({ from: String(from) }),
      signal,
    },
  );

/** Leaves out the message at `from` and all after it. The same press again is the same change. */
export const leaveOut = (id: string, from: number, seen: Seen) =>
  api.request(
    endpoint("leaveOut"),
    (value) => parseApi(value, "LeftOut").left_out,
    { parameters: { id }, body: JSON.stringify({ from, ...seen }) },
  );

/** Brings back the part that begins at `from`, or everything. */
export const bringBack = (id: string, from: number | null, seen: Seen) =>
  api.request(
    endpoint("bringBack"),
    (value) => parseApi(value, "LeftOut").left_out,
    {
      parameters: { id },
      body: JSON.stringify({ ...backFrom(from), ...seen }),
    },
  );
