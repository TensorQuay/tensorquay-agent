import { ApiError } from "./error";

/**
 * Whether a page's read is tried again (WEB-U-557): only when the browser cut it before any answer, as Chromium does
 * with net::ERR_NETWORK_CHANGED when the machine's network interfaces change, and at most twice. A refusal, a missing
 * item or a server error is never read again here, so it says so at once.
 */
export function retryCutRead(failures: number, error: Error): boolean {
  return failures < 2 && error instanceof ApiError && error.code === "network";
}

/** The wait before such a read is tried again: short, as the cut is over by then (250 ms, then 500 ms). */
export function cutReadDelay(attempt: number): number {
  return 250 * 2 ** attempt;
}
