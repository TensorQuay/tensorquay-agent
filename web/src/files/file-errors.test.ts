import { describe, expect, it } from "vitest";

import { ApiError } from "../api/error";

import {
  BUSY_RETRIES,
  filesFailure,
  filesRetry,
  waitingForSlot,
} from "./file-errors";

// WEB-U-564: only a busy refusal is asked again, after the gateway's Retry-After within 1 to 10 s, a bounded number of
// times; then it says every slot is in use, with a way to try again.
describe("WEB-U-564 the files reads' retry", () => {
  const busy = (retryAfter?: number) =>
    new ApiError(429, "busy", "Busy.", retryAfter);

  it("asks again only while every slot is in use, a bounded number of times", () => {
    expect(waitingForSlot(busy(1))).toBe(true);
    expect(filesRetry.retry(0, busy(1))).toBe(true);
    expect(filesRetry.retry(BUSY_RETRIES - 1, busy(1))).toBe(true);
    expect(filesRetry.retry(BUSY_RETRIES, busy(1))).toBe(false);
    for (const other of [
      new ApiError(500, "internal", "Broken."),
      new ApiError(409, "sandbox_not_ready", "Not ready."),
      new Error("network"),
    ]) {
      expect(waitingForSlot(other)).toBe(false);
      expect(filesRetry.retry(0, other)).toBe(false);
    }
  });

  it("waits as the gateway asks, within 1 to 10 seconds", () => {
    expect(filesRetry.retryDelay(0, busy(3))).toBe(3000);
    expect(filesRetry.retryDelay(0, busy())).toBe(1000);
    expect(filesRetry.retryDelay(0, busy(0))).toBe(1000);
    expect(filesRetry.retryDelay(0, busy(120))).toBe(10_000);
  });

  it("says every slot is in use once it stops asking", () => {
    expect(filesFailure(busy(1), "files.goneFile")).toEqual({
      key: "files.busy",
      gone: false,
    });
    expect(
      filesFailure(new ApiError(500, "internal", "Broken."), "files.goneFile"),
    ).toEqual({ key: "files.failed", gone: false });
  });
});
