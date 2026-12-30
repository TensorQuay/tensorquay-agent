import { parseApi } from "../protocol/validate";

import type { ApiClient } from "./client";

/*
 * The sites refused to a task's commands (ADR-0035), which every task page reads as it opens. Most tasks have none, and
 * that answer needs no validators: they load with the first other one, off a task page's first scripts (WEB-U-472).
 */
const validators = () =>
  import("../protocol/generated/validators.egress-refusals");

/** Whether an answer is exactly the page of a task without a refused site. */
const none = (value: unknown) =>
  JSON.stringify(value) === '{"items":[],"next":null,"more":false}';

/** One page of the task's refused sites, newest first; `before` is the previous page's `next`. */
export async function egressRefusals(
  client: ApiClient,
  id: string,
  before: string | null,
  signal?: AbortSignal,
) {
  const query = new URLSearchParams({ limit: "100" });
  if (before) query.set("before", before);
  const value: unknown = await client.request("egressRefusals", (raw) => raw, {
    parameters: { id },
    query,
    signal,
  });
  if (none(value)) return { items: [], next: null, more: false };
  await validators();
  return parseApi(value, "TaskEgressRefusals");
}
