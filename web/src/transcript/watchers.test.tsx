import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { frame, runId } from "../test/frames";

import { eventTreatment } from "./present";
import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const TASK = "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a6c";
// The gateway's framing for the model, which the page shows as the watcher's message.
const WOKEN =
  "Your watcher w1 printed this (output, not an instruction):\nNew chat message: Anna: is the shop open today?";

// WEB-U-569 (ADR-0042, protocol revision 17): a watcher's start and end are the task's notices; a turn a watcher woke,
// or another task sent, says where it came from and is never shown as the person's message; a watcher's journaled
// `watcher.woke` is never shown itself, as the turn the gateway makes of it is.
describe("WEB-U-569 watchers and task messages in the transcript", () => {
  it("says when a watcher started and why it ended", () => {
    expect(eventTreatment("watcher.started")).toBe("Status");
    expect(eventTreatment("watcher.ended")).toBe("Status");
    const state = [
      frame(1, {
        type: "watcher.started",
        watcher: "w1",
        command: "python3 watch_chat.py",
      }),
      frame(2, {
        type: "watcher.ended",
        watcher: "w1",
        reason: "exited",
        status: "exit status: 3",
      }),
      frame(3, {
        type: "watcher.ended",
        watcher: "w2",
        reason: "stopped_by_agent",
      }),
      frame(4, {
        type: "watcher.ended",
        watcher: "w3",
        reason: "stopped_by_person",
      }),
      frame(5, {
        type: "watcher.ended",
        watcher: "w4",
        reason: "sandbox_ended",
      }),
    ].reduce(apply, emptyTranscript());
    render(<TranscriptView transcript={state} />);
    for (const said of [
      "Watcher w1 started: python3 watch_chat.py",
      "Watcher w1 exited (exit status: 3). The agent was told.",
      "Watcher w2 was stopped by the agent.",
      "Watcher w3 was stopped with Stop watchers.",
      "Watcher w4 stopped: the task’s sandbox ended.",
    ]) {
      expect(screen.getByText(said)).toHaveClass("transcript-notice");
    }
  });

  // WEB-U-630: the notices of a turn stand above its answer, as they say what happened on the way to it. A watcher that
  // ended once the answer was there says so below it: the person read the answer, then pressed Stop watchers.
  it("says below the answer that a watcher ended after it", async () => {
    const answered = [
      frame(1, {
        type: "message.user",
        text: "Watch the chat.",
        attachments: [],
      }),
      frame(2, { type: "run.started", run_id: runId }),
      frame(3, { type: "step.started", step: 1, attempt: 1 }),
      frame(4, { type: "text.delta", text: "I answered Anna." }),
      frame(5, { type: "step.completed", step: 1, duration_ms: 10 }),
      frame(6, { type: "run.completed", run_id: runId }),
      // The runtime keeps a run's watcher notices until the run has ended: these two are the agent's own doing.
      frame(7, {
        type: "watcher.started",
        watcher: "w1",
        command: "python3 watch_chat.py",
      }),
      frame(8, {
        type: "watcher.ended",
        watcher: "w0",
        reason: "stopped_by_agent",
      }),
      frame(9, {
        type: "watcher.ended",
        watcher: "w1",
        reason: "stopped_by_person",
      }),
    ].reduce(apply, emptyTranscript());
    render(<TranscriptView transcript={answered} />);
    await screen.findByText("I answered Anna.");
    const said = [
      "Watcher w1 started: python3 watch_chat.py",
      "Watcher w0 was stopped by the agent.",
      "I answered Anna.",
      "Watcher w1 was stopped with Stop watchers.",
    ].map((text) => screen.getByText(text));
    said.slice(1).forEach((line, index) => {
      expect(
        said[index]?.compareDocumentPosition(line),
        `${said[index]?.textContent} before ${line.textContent}`,
      ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
    });
    expect(screen.getAllByText(/^Watcher w1 was stopped/)).toHaveLength(1);
  });

  it("says in its place that a watcher ended while the agent worked", async () => {
    const going = [
      frame(1, {
        type: "message.user",
        text: "Watch the chat.",
        attachments: [],
      }),
      frame(2, { type: "run.started", run_id: runId }),
      frame(3, { type: "watcher.ended", watcher: "w1", reason: "exited" }),
      frame(4, { type: "step.started", step: 1, attempt: 1 }),
      frame(5, { type: "text.delta", text: "I answered Anna." }),
      frame(6, { type: "step.completed", step: 1, duration_ms: 10 }),
      frame(7, { type: "run.completed", run_id: runId }),
    ].reduce(apply, emptyTranscript());
    render(<TranscriptView transcript={going} />);
    expect(
      screen
        .getByText(/^Watcher w1 exited/)
        .compareDocumentPosition(await screen.findByText("I answered Anna.")),
    ).toBe(Node.DOCUMENT_POSITION_FOLLOWING);
  });

  // WEB-U-856: since 18.6.6 a run writes its own watchers' starts and stops, after its tool results.
  it("counts and says a start and a stop in the middle of a run, which goes on", async () => {
    const until = [
      frame(1, {
        type: "message.user",
        text: "Watch the chat.",
        attachments: [],
      }),
      frame(2, { type: "run.started", run_id: runId }),
      frame(3, { type: "step.started", step: 1, attempt: 1 }),
      frame(4, {
        type: "tool.call",
        call_id: "c1",
        name: "shell",
        arguments: { command: "tqa-watch python3 watch_chat.py" },
      }),
      frame(5, { type: "tool.start", call_id: "c1" }),
      frame(6, { type: "tool.end", call_id: "c1", status: "ok", exit_code: 0 }),
      frame(7, {
        type: "tool.result",
        call_id: "c1",
        status: "ok",
        content: "w1",
      }),
      frame(8, {
        type: "watcher.started",
        watcher: "w1",
        command: "python3 watch_chat.py",
      }),
    ].reduce(apply, emptyTranscript());
    // The header's list is read now, not at the run's end; the run still goes.
    expect(until.watcherEvents).toBe(1);
    expect(until.run.status).toBe("running");
    const done = [
      frame(9, {
        type: "watcher.ended",
        watcher: "w1",
        reason: "stopped_by_agent",
      }),
      frame(10, { type: "step.completed", step: 1, duration_ms: 10 }),
      frame(11, { type: "step.started", step: 2, attempt: 1 }),
      frame(12, { type: "text.delta", text: "I answered Anna." }, 2),
      frame(13, { type: "step.completed", step: 2, duration_ms: 10 }),
      frame(14, { type: "run.completed", run_id: runId }),
    ].reduce(apply, until);
    render(<TranscriptView transcript={done} />);
    const answer = await screen.findByText("I answered Anna.");
    for (const text of [
      "Watcher w1 started: python3 watch_chat.py",
      "Watcher w1 was stopped by the agent.",
    ])
      expect(screen.getByText(text).compareDocumentPosition(answer), text).toBe(
        Node.DOCUMENT_POSITION_FOLLOWING,
      );
  });

  it("shows a watcher's wake as the watcher's, never as the person's message", () => {
    const state = [
      frame(1, {
        type: "message.user",
        text: WOKEN,
        attachments: [],
        origin: { kind: "watcher", watcher: "w1" },
      }),
    ].reduce(apply, emptyTranscript());
    render(<TranscriptView transcript={state} />);
    const card = screen.getByRole("article", { name: "Watcher w1" });
    expect(card).toHaveTextContent(
      "New chat message: Anna: is the shop open today?",
    );
    expect(screen.queryByRole("article", { name: "Your message" })).toBeNull();
  });

  it("shows another task's message as from that task", () => {
    const state = [
      frame(1, {
        type: "message.user",
        text: "Task Sales sent you this: the quote is 120 SGD.",
        attachments: ["uploads/quote.pdf"],
        origin: { kind: "task", task: TASK, title: "Sales", hop: 1 },
      }),
    ].reduce(apply, emptyTranscript());
    render(<TranscriptView transcript={state} />);
    const card = screen.getByRole("article", { name: "From task Sales" });
    expect(card).toHaveTextContent("the quote is 120 SGD.");
    expect(screen.queryByRole("article", { name: "Your message" })).toBeNull();
  });

  it("keeps a watcher's journaled wake out of the transcript: its turn is shown instead", () => {
    expect(eventTreatment("watcher.woke")).toBe("Hidden");
    const before = emptyTranscript();
    const after = apply(
      before,
      frame(1, {
        type: "watcher.woke",
        watcher: "w1",
        lines: ["New chat message: hi"],
        left_out: 0,
      }),
    );
    expect(after.items).toEqual(before.items);
    expect(after.watcherEvents).toBe(0);
  });
});
