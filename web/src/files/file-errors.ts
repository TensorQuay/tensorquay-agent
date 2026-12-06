import { ApiError } from "../api/error";
import type { MessageKey } from "../i18n/translate";

/** What the panel says when the gateway refuses; `gone` names the missing folder or file. */
export function filesFailure(
  error: unknown,
  gone: MessageKey,
): { key: MessageKey; gone: boolean } {
  const code = error instanceof ApiError ? error.code : "";
  if (code === "files_unavailable")
    return { key: "files.unavailable", gone: false };
  if (code === "not_found" || code === "path_invalid")
    return { key: gone, gone: true };
  if (code === "busy") return { key: "files.busy", gone: false };
  return { key: "files.failed", gone: false };
}

/**
 * A read refused because every slot is in use (`429 busy`): on a microVM task the files need the task's sandbox,
 * and the gateway first asks an idle one to make room (ADR-0030's amendment of 6 Dec 2026). The read is asked
 * again by itself, and the panel says it is waiting.
 */
export function waitingForSlot(error: unknown): boolean {
  return error instanceof ApiError && error.code === "busy";
}

/** How many times a busy read is asked again: some minutes, as the gateway holds each ask a few seconds first. */
export const BUSY_RETRIES = 40;

/** A files read's retry: only while every slot is in use, after the gateway's Retry-After (1 to 10 s). */
export const filesRetry = {
  retry: (failures: number, error: unknown) =>
    waitingForSlot(error) && failures < BUSY_RETRIES,
  retryDelay: (_failures: number, error: unknown) =>
    Math.min(
      10,
      Math.max(1, error instanceof ApiError ? (error.retryAfter ?? 1) : 1),
    ) * 1000,
};
