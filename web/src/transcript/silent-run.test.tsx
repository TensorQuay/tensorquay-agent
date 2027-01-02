import { render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { frame, runId } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const SEEN = "The agent finished without an answer. Write to it to go on.";
const QUIET = "The agent finished without a closing message.";

type Origin = { kind: "watcher"; watcher: string };

type Last = { type: "reasoning.delta" | "text.delta"; text: string } | null;

/** A run that did some work and then ended on `last`: nothing, its thinking alone, or words; `asked` once more for them. */
function frames(
  last: Last,
  { origin, before, asked = true }: Partial<Options> = {},
) {
  const call = { call_id: "c-1", name: "read_file" };
  const retry = { attempt: 1, delay_ms: 0, reason: "empty_response" };
  const first = [
    { type: "message.user", text: "Anything new?", attachments: [], origin },
    { type: "run.started", run_id: runId },
    { type: "step.started", step: 1, attempt: 1 },
    ...(before ? [{ type: "text.delta", text: before }] : []),
    { type: "tool.call", ...call, arguments: { path: "a" } },
    {
      type: "model.completed",
      step: 1,
      attempt: 1,
      finish_reason: "tool_calls",
    },
    { type: "tool.start", call_id: "c-1" },
    {
      type: "tool.result",
      call_id: "c-1",
      status: "ok",
      content: "nothing new",
    },
    { type: "step.completed", step: 1, duration_ms: 400 },
  ];
  const second = [
    { type: "step.started", step: 2, attempt: 1 },
    ...(asked
      ? [
          { type: "provider.retry", ...retry },
          { type: "step.started", step: 2, attempt: 2 },
        ]
      : []),
    ...(last ? [last] : []),
    { type: "model.completed", step: 2, attempt: 2, finish_reason: "stop" },
    { type: "step.completed", step: 2, duration_ms: 400 },
    { type: "run.completed", run_id: runId },
  ];
  return [...first, ...second].map((event, index) =>
    frame(
      index + 1,
      event as unknown as Parameters<typeof frame>[1],
      index < first.length ? 1 : 2,
    ),
  );
}
type Options = { origin: Origin; before: string; asked: boolean };

const draw = (seen: ReturnType<typeof frames>) =>
  render(<TranscriptView transcript={seen.reduce(apply, emptyTranscript())} />);

const shown = (last: Last, options?: Partial<Options>) =>
  draw(frames(last, options));

// The Product Owner, 1 Jan 2027: an agent with nothing to say ended red, "Send the message again". It did its work: the
// person who asked reads that no answer came and how to go on, and a watcher's run says it in passing.
describe("WEB-U-955 a run that ended without words", () => {
  it("tells the person who asked that no answer came, and how to go on", async () => {
    const { container } = shown(null);
    const line = await screen.findByText(SEEN);
    expect(line).toBeVisible();
    expect(line).not.toHaveAttribute("data-tone", "muted");
    expect(container).not.toHaveTextContent(/Send the message again/);
    // Its end line doesn't say that it answered, either.
    expect(container).toHaveTextContent(/Finished Jan 1, 2026/);
    expect(container).not.toHaveTextContent(/Answered/);
    expect(container.querySelector('[data-tone="danger"]')).toBeNull();
  });

  it("says it quietly after a watcher's run", async () => {
    const { container } = shown(null, {
      origin: { kind: "watcher", watcher: "w1" },
    });
    expect(await screen.findByText(QUIET)).toHaveAttribute(
      "data-tone",
      "muted",
    );
    expect(container).not.toHaveTextContent(SEEN);
  });

  it("says it quietly where the agent said something on its way", async () => {
    const { container } = shown(null, { before: "I look at the builds." });
    expect(await screen.findByText(QUIET)).toHaveAttribute(
      "data-tone",
      "muted",
    );
    expect(container).not.toHaveTextContent(SEEN);
  });

  it("says nothing of it where the agent answered", async () => {
    const { container } = shown({ type: "text.delta", text: "All quiet." });
    await screen.findByText("All quiet.");
    expect(container).not.toHaveTextContent(/The agent finished without/);
    expect(container).toHaveTextContent(/Answered Jan 1, 2026/);
  });

  it("says nothing of it while a long task is still coming in, wherever it is cut", async () => {
    const all = frames({ type: "text.delta", text: "All quiet." });
    for (let end = 2; end <= all.length; end += 1) {
      const { container, unmount } = draw(all.slice(0, end));
      await screen.findByText("Anything new?");
      expect(container).not.toHaveTextContent(/The agent finished without/);
      unmount();
    }
  });

  it("says nothing of it where the answer is of a kind this page doesn't know", async () => {
    const { container } = shown(null, { asked: false });
    await screen.findByText("Anything new?");
    expect(container).not.toHaveTextContent(/The agent finished without/);
    expect(container).toHaveTextContent(/Answered Jan 1, 2026/);
  });
});

describe("WEB-U-956 a server that puts its answer into the thinking", () => {
  it("keeps the thinking readable beside the line", async () => {
    const thought = "The build passed; tell them so.";
    const { container } = shown({ type: "reasoning.delta", text: thought });
    expect(await screen.findByText(SEEN)).toBeVisible();
    expect(screen.getByText(/^Thought for /).closest("details")).not.toBeNull();
    expect(container).toHaveTextContent(thought);
  });
});
