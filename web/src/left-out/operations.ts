/**
 * The gateway operations that leave out a part of a task and bring it back (ADR-0048). They live here, not in
 * src/api/operations.ts, so a task page's first scripts carry none of them (WEB-U-014); the parity check reads this table
 * too.
 */
export const leftOutOperations = {
  previewLeaveOut: {
    method: "GET",
    path: "/api/v1/conversations/{id}/history/left-out",
  },
  leaveOut: {
    method: "PUT",
    path: "/api/v1/conversations/{id}/history/left-out",
  },
  bringBack: {
    method: "POST",
    path: "/api/v1/conversations/{id}/history/left-out/bring-back",
  },
} as const;
