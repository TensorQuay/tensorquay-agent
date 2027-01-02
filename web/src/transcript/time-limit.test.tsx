import { cleanup, render } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";

import type { Event, ServerFrame } from "../protocol/generated/protocol";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptTurns } from "./TranscriptTurns";

const ONE =
  "The watcher is still running. Its next report starts the next answer.";
const TWO =
  "The watchers are still running. Their next report starts the next answer.";
const CUT =
  "This answer reached its time limit. Send a message to continue where it stopped.";

/** A message, its run, and the run's end. */
const turn = (at: number, run: string, end: Event) =>
  [
    { type: "message.user", text: `message of ${run}`, attachments: [] },
    { type: "run.started", run_id: run },
    end,
  ].map((event, index) => ({
    type: "event",
    seq: at + index,
    ts: "2026-12-31T08:00:00Z",
    run_id: index === 0 ? null : run,
    event,
  }));
const failed = (run: string, code: string, reason: string) =>
  ({ type: "run.failed", run_id: run, code, reason }) as Event;
const cut = (run: string) => failed(run, "budget", "budget.wall_clock");

function page(frames: ReturnType<typeof turn>, watching: number) {
  cleanup();
  const transcript = frames.reduce(
    (state, frame) => apply(state, frame as unknown as ServerFrame),
    emptyTranscript(),
  );
  const { container } = render(
    <TranscriptTurns transcript={transcript} watching={watching} />,
  );
  return [...container.querySelectorAll(".turn-outcome")].map(
    (line) => line.textContent,
  );
}

// Found on 31 Dec 2026: a watching task's run ended at its 30 minutes, the page said that the task had run out of time, and
// nothing said that the watcher goes on.
describe("WEB-U-967 a run cut at its time limit says what goes on", () => {
  afterEach(cleanup);

  it("WEB-U-967 names the answer, and the watchers that go on", () => {
    const frames = turn(1, "r-1", cut("r-1"));
    expect(page(frames, 0)).toEqual([CUT]);
    expect(page(frames, 1)).toEqual([`${CUT} ${ONE}`]);
    expect(page(frames, 2)).toEqual([`${CUT} ${TWO}`]);
  });

  it("WEB-U-967 says it under the newest run alone, and after no other failure", () => {
    const older = [
      ...turn(1, "r-1", cut("r-1")),
      ...turn(4, "r-2", cut("r-2")),
    ];
    expect(page(older, 1)).toEqual([CUT, `${CUT} ${ONE}`]);
    for (const [code, reason] of [
      ["budget", "the run's step budget was reached"],
      ["budget", "budget.output_tokens"],
      ["internal", "x"],
    ] as const)
      expect(
        page(turn(1, "r-1", failed("r-1", code, reason)), 1)[0],
      ).not.toMatch(/still running|time limit/);
  });
});
