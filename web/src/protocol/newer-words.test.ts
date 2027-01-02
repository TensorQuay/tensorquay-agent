import { describe, expect, it } from "vitest";

import { english } from "../i18n/translate";
import { frame } from "../test/frames";
import { noticeText } from "../transcript/notice-copy";
import { apply, emptyTranscript } from "../transcript/reducer";

import { parseFrame } from "./validate";

const failed = {
  type: "run.failed",
  run_id: "run-1",
  reason: "http 400",
  code: "provider_error",
} as const;
const event = (more: object) => ({
  ...frame(7, failed),
  event: { ...failed, ...more },
});
const error = (more: object) => ({
  type: "error",
  seq: null,
  code: "sandbox_failed",
  message: "The environment didn't start.",
  retryable: true,
  ...more,
});
const cancelled = (more: object) => ({
  ...frame(8, { type: "run.cancelled", run_id: "run-1" }),
  event: { type: "run.cancelled", run_id: "run-1", ...more },
});
const read = (value: object) => parseFrame(JSON.stringify(value));

// WEB-U-813: these words only add to what a frame says, and each list may get another word in a later version. A page left
// open over that upgrade refused the whole frame, which ended its stream for good. It now goes without the word: what it
// doesn't know is never used, and everything else in the frame is still checked.
describe("WEB-U-813 a word newer than this page", () => {
  it.each([
    ["run.failed's failure", event, { failure: "newer_word" }],
    ["run.failed's provider_code", event, { provider_code: "Newer.Form-1" }],
    ["error's cause", error, { cause: "newer_word" }],
    ["run.cancelled's cause", cancelled, { cause: "newer_word" }],
  ])("%s is left out, and the frame is read", (_, make, word) => {
    expect(read(make(word))).toEqual(make({}));
  });

  it("keeps the words it does know beside it, and a newer code", () => {
    expect(
      read(event({ failure: "refused", provider_code: "Newer.Form-1" })),
    ).toEqual(event({ failure: "refused" }));
    expect(
      read(
        event({
          code: "newer_code",
          failure: "newer_word",
          provider_code: "insufficient_quota",
        }),
      ),
    ).toEqual(
      event({ code: "newer_code", provider_code: "insufficient_quota" }),
    );
  });

  // This one the page has a sentence for each of, so it is no mere addition: the watcher's end is still said.
  it("says that a watcher ended, whatever a newer reason is", () => {
    const ended = (reason: unknown) => ({
      ...frame(9, {
        type: "watcher.ended",
        watcher: "w1",
        reason: "exited",
      }),
      event: { type: "watcher.ended", watcher: "w1", reason },
    });
    const parsed = read(ended("newer_word"));
    if (parsed.type !== "event") throw new Error("not an event");
    expect(parsed.event).toEqual({ type: "watcher.ended", watcher: "w1" });
    const state = apply({ ...emptyTranscript(), lastSeq: 8 }, parsed);
    expect(state.watcherEvents).toBe(1);
    const said = state.items.at(-1);
    expect(said?.kind === "notice" && noticeText(said.copy, english)).toBe(
      "Watcher w1 ended.",
    );
    expect(read(ended("stopped_by_person"))).toEqual(
      ended("stopped_by_person"),
    );
    expect(() => read(ended(3))).toThrow("Invalid protocol event");
  });

  it("changes nothing of a frame it knows whole", () => {
    for (const known of [
      event({ failure: "passing", provider_code: "429" }),
      error({ cause: "image" }),
      cancelled({ cause: "account_off" }),
      cancelled({}),
    ])
      expect(read(known)).toEqual(known);
  });

  it("still refuses what is wrong in any other way", () => {
    for (const wrong of [
      event({ failure: 3 }),
      event({ failure: { word: "refused" } }),
      event({ failure: "newer_word", reason: 3 }),
      event({ failure: "newer_word", run_id: "" }),
      error({ cause: ["image"] }),
      error({ cause: "newer_word", retryable: "yes" }),
    ])
      expect(() => read(wrong)).toThrow("Invalid protocol event");
  });
});
