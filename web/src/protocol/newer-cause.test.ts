import { describe, expect, it } from "vitest";

import { parseApi, parseFrame } from "./validate";
import "./generated/validators.queued-messages.js";

const frame = {
  type: "error",
  seq: null,
  code: "sandbox_failed",
  message: "m",
  retryable: true,
};
const message = {
  id: "9",
  text: "x",
  attachments: [],
  author: {
    id: "0195d8c0-0000-7000-8000-0000000000aa",
    email: "a@example.invalid",
  },
  created_at: "2026-01-01T00:00:00Z",
  state: "dropped",
  reason: "sandbox_failed",
};

describe("WEB-U-819 a cause newer than the page", () => {
  it("is left out of a frame that is otherwise well formed", () => {
    expect(parseFrame(JSON.stringify({ ...frame, cause: "memory" }))).toEqual({
      ...frame,
      cause: "memory",
    });
    expect(parseFrame(JSON.stringify({ ...frame, cause: "flood" }))).toEqual(
      frame,
    );
    // With a code that is newer too.
    const newer = { ...frame, code: "newer_code" };
    expect(parseFrame(JSON.stringify({ ...newer, cause: "flood" }))).toEqual(
      newer,
    );
  });

  it("excuses nothing else in the frame", () => {
    for (const wrong of [
      { ...frame, cause: "flood", retryable: "yes" },
      { ...frame, cause: 3 },
    ])
      expect(() => parseFrame(JSON.stringify(wrong))).toThrow(
        "Invalid protocol event",
      );
  });

  it("leaves the list of waiting messages readable", () => {
    const list = { items: [{ ...message, cause: "flood" }] };
    expect(parseApi(list, "QueuedMessages")).toEqual(list);
    expect(() =>
      parseApi({ items: [{ ...message, reason: "flood" }] }, "QueuedMessages"),
    ).toThrow();
  });
});
