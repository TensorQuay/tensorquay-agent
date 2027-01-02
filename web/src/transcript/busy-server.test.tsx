import { act, render, screen, within } from "@testing-library/react";
import { afterEach, describe, expect, it, vi } from "vitest";

import { frame, runId } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const start = [
  frame(1, { type: "message.user", text: "Summarize", attachments: [] }),
  frame(2, { type: "run.started", run_id: runId }),
  frame(3, { type: "step.started", step: 1 }),
];
const busy = (seq: number, delay: number, words?: string) =>
  frame(seq, {
    type: "provider.retry",
    attempt: 1,
    reason: "rate_limited",
    delay_ms: delay,
    ...(words ? { provider_message: words } : {}),
  });
/** The time of frame `seq` (the helper's clock), plus `seconds`. */
const after = (seq: number, seconds: number) =>
  Date.UTC(2026, 0, 1) + seq * 100 + seconds * 1000;
const show = (frames: ReturnType<typeof frame>[]) =>
  render(
    <TranscriptView transcript={frames.reduce(apply, emptyTranscript())} />,
  );
const pass = (ms: number) =>
  act(async () => {
    vi.advanceTimersByTime(ms);
    await Promise.resolve();
  });

afterEach(() => vi.useRealTimers());

// WEB-U-958 (found on 1 Jan 2027): a task waited 30 s for a busy server, and the page said "Waiting for the model to start
// answering… 28 s" although nobody had been asked yet.
describe("WEB-U-958 waiting for a busy model server", () => {
  it("says that the server is busy and when it is asked again, counting down", async () => {
    vi.useFakeTimers({ now: after(4, 12) });
    show([...start, busy(4, 30_000, "Too many requests")]);
    const group = screen.getByRole("group", { name: "Activity" });
    expect(
      within(group).getByText(
        "The model server is busy; trying again in 18 s.",
      ),
    ).toBeVisible();
    // Said once: neither the model's silence nor the retry's own line beside it, and no second time counts up.
    expect(group).not.toHaveTextContent(/Waiting for the model|slow down/);
    expect(group).not.toHaveTextContent(/ · \d/);
    expect(within(group).getByText("Too many requests")).toBeVisible();
    await pass(8000);
    expect(group).toHaveTextContent("trying again in 10 s.");
  });

  // Found by a review on 1 Jan 2027: half an answer stood still for up to two minutes, and the page said nothing at all.
  it("counts down beside an answer that broke off, too", () => {
    vi.useFakeTimers({ now: after(5, 12) });
    show([
      ...start,
      frame(4, { type: "text.delta", text: "The first half of" }),
      busy(5, 30_000),
    ]);
    expect(
      screen.getByText("The model server is busy; trying again in 18 s."),
    ).toBeVisible();
  });

  it("goes back to the model once the server is asked again", async () => {
    vi.useFakeTimers({ now: after(4, 29) });
    const frames = [...start, busy(4, 30_000)];
    const { rerender } = show(frames);
    await pass(5000);
    // The time is over and the next try's frame is still on its way: never "in 0 s" or less.
    expect(screen.queryByText(/trying again in/)).toBeNull();
    const asked = [
      ...frames,
      frame(5, { type: "step.started", step: 1, attempt: 2 }),
    ];
    rerender(
      <TranscriptView transcript={asked.reduce(apply, emptyTranscript())} />,
    );
    expect(screen.queryByText(/trying again in/)).toBeNull();
    expect(
      screen.getByText("The model server asked to slow down; trying again."),
    ).toBeVisible();
  });

  it("never says more than the server asked for, where the page's clock is a second behind the frame", () => {
    vi.useFakeTimers({ now: after(4, -0.9) });
    show([...start, busy(4, 30_000)]);
    expect(
      screen.getByText("The model server is busy; trying again in 30 s."),
    ).toBeVisible();
  });

  it("gives a wait of a second or two no countdown", () => {
    vi.useFakeTimers({ now: after(4, 0) });
    show([...start, busy(4, 1500)]);
    expect(screen.queryByText(/trying again in/)).toBeNull();
  });

  it("counts nothing once the run has ended", () => {
    vi.useFakeTimers({ now: after(5, 1) });
    show([
      ...start,
      busy(4, 30_000),
      frame(5, { type: "run.cancelled", run_id: runId }),
    ]);
    expect(screen.queryByText(/trying again in/)).toBeNull();
  });
});

// WEB-U-959: the server named a time past the two minutes a run waits, so the run ended at once.
describe("WEB-U-959 a busy server that asks for a long wait", () => {
  it("names the time it asked for, and no code of ours", async () => {
    const { container } = show([
      ...start,
      frame(4, {
        type: "run.failed",
        run_id: runId,
        code: "provider_error",
        reason: "rate_limited: asked to wait 600 s",
      }),
    ]);
    expect(
      await screen.findByText(
        /It asked to wait 10 min\. Try again after that, or choose another model\./,
      ),
    ).toBeVisible();
    expect(container).toHaveTextContent(
      "The model server is limiting requests",
    );
    expect(container).not.toHaveTextContent("asked to wait 600 s");
  });
});
