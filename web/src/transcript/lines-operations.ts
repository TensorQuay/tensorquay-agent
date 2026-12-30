/**
 * The gateway operations on a watcher's lines that wait after a failed run (ADR-0048 section 14). They live here, not in
 * src/api/operations.ts, so a task page's first scripts carry none of them (WEB-U-014); the parity check reads this table
 * too.
 */
export const linesOperations = {
  sendWatcherLines: {
    method: "POST",
    path: "/api/v1/conversations/{id}/watchers/lines/send",
  },
  dropWatcherLines: {
    method: "POST",
    path: "/api/v1/conversations/{id}/watchers/lines/drop",
  },
} as const;
