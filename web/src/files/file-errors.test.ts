import { describe, expect, it } from "vitest";

import { ApiError } from "../api/error";

import { BUSY_RETRIES, filesRetry, waitingForSlot } from "./file-errors";
import { filesFailure, mayLoadLater } from "./file-failure";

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

// WEB-U-912: a press on Files, Changes or a preview while the task's environment is being prepared (GW-I-749).
describe("WEB-U-912 the files of a task whose environment isn't ready", () => {
  it("says so, and that asking again helps", () => {
    const { key, gone } = filesFailure(
      new ApiError(409, "sandbox_not_ready", "No."),
      "files.goneFile",
    );
    expect({ key, gone }).toEqual({ key: "files.notReady", gone: false });
    expect(mayLoadLater(key)).toBe(true);
  });
});

// WEB-U-628 (backs GW-I-461): the files of a workspace whose share was taken back, or lowered to "Can view".
describe("WEB-U-628 the files page says why it shows nothing", () => {
  it("says that the reader has no access any more, and offers no useless Try again", () => {
    const { key, gone } = filesFailure(
      new ApiError(403, "forbidden", "No."),
      "files.goneFolder",
    );
    expect({ key, gone }).toEqual({ key: "files.noAccess", gone: false });
    expect(mayLoadLater(key)).toBe(false);
  });

  it("says that the files need someone who can edit to be working, with Try again", () => {
    const { key, gone } = filesFailure(
      new ApiError(409, "workspace_editor_needed", "No."),
      "files.goneFolder",
    );
    expect({ key, gone }).toEqual({ key: "files.needsEditor", gone: false });
    expect(mayLoadLater(key)).toBe(true);
  });

  it("keeps Try again for a slot and for anything unknown, not for what is gone", () => {
    expect(mayLoadLater("files.busy")).toBe(true);
    expect(mayLoadLater("files.failed")).toBe(true);
    expect(mayLoadLater("files.goneFolder")).toBe(false);
    expect(mayLoadLater("files.unavailable")).toBe(false);
  });
});
