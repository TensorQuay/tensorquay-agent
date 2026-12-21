import type { ScreenNotices } from "../protocol/generated/api";
import { newerCauses, parseApi } from "../protocol/validate";

import type { ApiClient } from "./client";

/*
 * A desktop task's stored screen notices (ADR-0039 section 6), read only on a desktop task: their validators load with
 * the first read, off a task page's first scripts (WEB-U-472).
 */
const validators = () =>
  import("../protocol/generated/validators.screen-notices");

/**
 * The stored list, validated: a hand-back cause newer than this page reads as a neutral end, never a refused list
 * (WEB-U-682).
 */
export function decodeScreenNotices(value: unknown): ScreenNotices {
  const { checked, kept } = newerCauses(value);
  parseApi(checked, "ScreenNotices");
  return kept as ScreenNotices;
}

/** A desktop task's stored screen notices, oldest first. */
export async function screenNotices(
  client: ApiClient,
  id: string,
  signal?: AbortSignal,
) {
  await validators();
  return client.request("screenNotices", decodeScreenNotices, {
    parameters: { id },
    signal,
  });
}
