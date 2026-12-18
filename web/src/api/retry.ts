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

/**
 * Whether a read that nothing else would repeat is tried again by itself (WEB-U-640, WEB-U-641), four times at most:
 * only after a fault that passes, which is a cut connection, no answer in time, or a server's own error (5xx). A
 * refusal and an answer that can't be read stay as they are: asking again changes neither.
 */
export function retryPassing(failures: number, error: Error): boolean {
  return (
    failures < 4 &&
    error instanceof ApiError &&
    (error.status >= 500 ||
      error.code === "network" ||
      error.code === "timeout")
  );
}

/** The wait before such a read is tried again: 1, 2, 4, then 8 s. */
export function passingDelay(attempt: number): number {
  return 1_000 * 2 ** attempt;
}
