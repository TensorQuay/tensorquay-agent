import { render, screen } from "@testing-library/react";
import { describe, expect, it, vi } from "vitest";

import { transcriptFrames } from "../test/frames";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptTurns } from "./TranscriptTurns";

const asked = vi.hoisted(() => ({ times: 0 }));
vi.mock("./AssistantMarkdown", () => {
  asked.times += 1;
  return { AssistantMarkdown: ({ text }: { text: string }) => <p>{text}</p> };
});

// WEB-U-744 (28 Dec 2026): a page whose task worked on while the server was upgraded asked for the answer's own code only
// with the answer's first word, when the new version no longer had it: the whole conversation gave way to a failure.
describe("WEB-U-744 the answer's code is there before the answer", () => {
  it("is asked for once a message stands in the conversation, while the model still thinks", async () => {
    // The message, its run's start, its first step and the thinking; no word of the answer.
    const thinking = transcriptFrames
      .slice(1, 5)
      .reduce(
        (state, frame) => apply(state, frame as Parameters<typeof apply>[1]),
        emptyTranscript(),
      );
    render(<TranscriptTurns transcript={thinking} />);
    expect(screen.getByText("Summarize the workspace.")).toBeVisible();
    await vi.waitFor(() => expect(asked.times).toBe(1));
  });
});
