import type { ApiClient } from "./client";

/*
 * How the list is checked, and what a page does with a word newer than itself, load with the first read, off a task page's
 * first scripts (WEB-U-472).
 */
const validators = () =>
  import("../protocol/generated/validators.screen-notices");

/**
 * A desktop task's stored screen notices, oldest first (ADR-0039 section 6), read only on a desktop task.
 */
export async function screenNotices(
  client: ApiClient,
  id: string,
  signal?: AbortSignal,
) {
  const [{ decodeScreenNotices }] = await Promise.all([
    import("./stored-notices"),
    validators(),
  ]);
  return client.request("screenNotices", decodeScreenNotices, {
    parameters: { id },
    signal,
  });
}
