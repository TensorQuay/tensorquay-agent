import { act, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { frame, runId } from "../test/frames";

import { failureNext, failureReason } from "./failure-copy";
import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const start = [
  frame(1, { type: "message.user", text: "Summarize", attachments: [] }),
  frame(2, { type: "run.started", run_id: runId }),
  frame(3, { type: "step.started", step: 1 }),
];
/** The time of frame `seq` (the helper's clock), plus `seconds`. */
const after = (seq: number, seconds: number) =>
  Date.UTC(2026, 0, 1) + seq * 100 + seconds * 1000;
const show = (frames: ReturnType<typeof frame>[]) =>
  render(
    <TranscriptView transcript={frames.reduce(apply, emptyTranscript())} />,
  );
const STILL =
  "Nothing to show yet: the model may be thinking or writing. You can wait, or stop";

afterEach(() => vi.useRealTimers());

// WEB-U-957 (found on 1 Jan 2027): a server that sent signs of life and no word held a task for eleven minutes, and the
// page only counted.
describe("WEB-U-957 a model server that writes nothing", () => {
  it("says after two minutes that nothing came, what may be behind it, and what a person can do", async () => {
    vi.useFakeTimers({ now: after(3, 115) });
    show(start);
    expect(screen.queryByText(STILL)).toBeNull();
    await act(async () => {
      vi.advanceTimersByTime(6000);
      await Promise.resolve();
    });
    expect(screen.getByText(STILL)).toBeVisible();
    expect(
      screen.queryByText("Waiting for the model to start answering…"),
    ).toBeNull();
  });

  it("never says so while the model thinks in sight, however long", () => {
    vi.useFakeTimers({ now: after(4, 1800) });
    show([
      ...start,
      frame(4, { type: "reasoning.delta", text: "Let me see." }),
    ]);
    expect(screen.queryByText(STILL)).toBeNull();
    expect(screen.getByText("Thinking…")).toBeVisible();
  });

  it("says why it was asked again", () => {
    vi.useFakeTimers({ now: after(5, 1) });
    show([
      ...start,
      frame(4, {
        type: "provider.retry",
        attempt: 1,
        reason: "no_first_word",
        delay_ms: 1000,
      }),
      frame(5, { type: "step.started", step: 1, attempt: 2 }),
    ]);
    expect(
      screen.getByText(
        "The model server answered but wrote nothing; trying again.",
      ),
    ).toBeVisible();
  });

  it("ends with what happened; an administrator is told which setting a slow thinker needs", () => {
    const run = {
      code: "provider_error",
      reason: "no_first_word",
      providerMessage: null,
    };
    expect(failureReason(run)).toBe(
      "The model server answered but wrote nothing for a long time",
    );
    expect(failureNext(run)).toBe(
      "Try again in a few minutes, or choose another model.",
    );
    expect(failureNext(run, undefined, true)).toBe(
      "If this model thinks for long without showing it, raise “First response within” in Settings › Administration › Models. Otherwise check its server, or choose another model.",
    );
  });
});
