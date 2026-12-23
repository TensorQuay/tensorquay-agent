import { parseApi } from "../protocol/validate";

import type { ApiClient } from "./client";

/*
 * A task's stored key uses (ADR-0037), which every task page reads as it opens. Most tasks have none, and that answer
 * needs no validators: they load with the first other one, off a task page's first scripts (WEB-U-472, WEB-U-749).
 */
const validators = () => import("../protocol/generated/validators.key-uses");

/** Whether an answer is exactly the page of a task without key uses. */
const none = (value: unknown) =>
  JSON.stringify(value) === '{"items":[],"next":null}';

/** One page of the task's stored key uses, newest first; `before` is the previous page's `next`. */
export async function keyUses(
  client: ApiClient,
  id: string,
  before: string | null,
  signal?: AbortSignal,
) {
  const query = new URLSearchParams({ limit: "100" });
  if (before) query.set("before", before);
  const value: unknown = await client.request("keyUses", (raw) => raw, {
    parameters: { id },
    query,
    signal,
  });
  if (none(value)) return { items: [], next: null };
  await validators();
  return parseApi(value, "TaskKeyUses");
}
