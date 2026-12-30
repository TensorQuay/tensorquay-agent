import { act, fireEvent, render, screen, within } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import { I18nProvider } from "../i18n/I18nProvider";
import { parseFrame, type ParsedFrame } from "../protocol/validate";
import { turns, refused, type TurnStory } from "../test/turns";
import { apply, emptyTranscript } from "../transcript/reducer";
import { TranscriptView } from "../transcript/TranscriptView";
import { preloadTurns } from "../transcript/turns-loader";

import { counted, partAt } from "./parts";

const story = (count: number): TurnStory[] =>
  Array.from({ length: count }, (_, index) => ({
    text: `Message ${index + 1}`,
  }));

async function shown(
  stories: TurnStory[],
  parts: (at: number[], last: number) => { from: number; through: number }[],
) {
  await preloadTurns();
  const { frames, at, last } = turns(stories);
  const view = render(
    <I18nProvider>
      <TranscriptView
        transcript={frames.reduce(apply, emptyTranscript())}
        leftOut={parts(at, last)}
      />
    </I18nProvider>,
  );
  // The fold's code comes with the first part that is left out.
  await screen.findAllByRole("region", { name: "Left out" }).catch(() => []);
  return { ...view, at, last };
}

// ADR-0048, section 2: what the person left out of the task is one line on the page, from the gateway's own list, so a
// reload and another tab show the same. It can be read; nothing in it acts.
describe("WEB-U-737 a left-out part is one line", () => {
  it("folds the turns of the part and keeps the others, in their places", async () => {
    await shown(story(5), (at) => [{ from: at[1]!, through: at[3]! - 1 }]);
    const items = screen.getByTestId("transcript");
    const fold = within(items).getByRole("region", { name: "Left out" });
    expect(fold).toHaveTextContent(
      "2 messages left out · The agent doesn’t see this",
    );
    expect(screen.queryByText("Message 2")).toBeNull();
    expect(screen.queryByText("Message 3")).toBeNull();
    const order = [...items.children].map(
      (child) =>
        /Message \d/.exec(child.textContent)?.[0] ??
        child.getAttribute("aria-label"),
    );
    expect(order).toEqual(["Message 1", "Left out", "Message 4", "Message 5"]);
  });

  it("opens to be read, and nothing in it acts", async () => {
    const { container } = await shown(
      [
        { text: "First" },
        {
          text: "Second",
          calls: [
            {
              name: "write_file",
              arguments: { path: "plan.md", content: "x" },
            },
          ],
        },
        { text: "Third", failed: refused },
      ],
      (at, last) => [{ from: at[1]!, through: last }],
    );
    const line = screen.getByRole("button", { name: /2 messages left out/ });
    expect(line).toHaveAttribute("aria-expanded", "false");
    fireEvent.click(line);
    expect(line).toHaveAttribute("aria-expanded", "true");
    const kept = container.querySelector(
      `[id="${line.getAttribute("aria-controls")}"]`,
    ) as HTMLElement;
    expect(within(kept).getByText("Second")).toBeVisible();
    expect(within(kept).getByText("Third")).toBeVisible();
    for (const name of [/^Open/, /Send again/, /Continue from here/, /Go back/])
      expect(within(kept).queryByRole("button", { name })).toBeNull();
    fireEvent.click(line);
    expect(screen.queryByText("Second")).toBeNull();
  });

  // TEST: WEB-U-910
  // Found by a review on 29 Dec 2026: the person has gone back and written nothing yet, and their watcher ends.
  it("says beside the line, never in it, what has come since", async () => {
    await preloadTurns();
    const { frames, at, last } = turns(story(3));
    const ended = parseFrame(
      JSON.stringify({
        type: "event",
        seq: last + 1,
        run_id: null,
        step: null,
        ts: "2026-01-01T00:01:00Z",
        event: {
          type: "watcher.ended",
          watcher: "w1",
          reason: "sandbox_ended",
        },
      }),
    );
    const view = (more: ParsedFrame[]) => (
      <I18nProvider>
        <TranscriptView
          transcript={[...frames, ...more].reduce(apply, emptyTranscript())}
          leftOut={[{ from: at[1]!, through: last }]}
        />
      </I18nProvider>
    );
    const { rerender } = render(view([]));
    const fold = await screen.findByRole("region", { name: "Left out" });
    expect(screen.queryByText(/w1/)).toBeNull();
    rerender(view([ended]));
    const said = screen.getByText(/w1/);
    expect(said).toBeVisible();
    expect(fold).not.toContainElement(said);
    expect(
      fold.compareDocumentPosition(said) & Node.DOCUMENT_POSITION_FOLLOWING,
    ).toBeTruthy();
    // Opened, it doesn't stand in there as well.
    fireEvent.click(
      screen.getByRole("button", { name: /2 messages left out/ }),
    );
    expect(screen.getAllByText(/w1/)).toHaveLength(1);
  });

  it("shows one line for each part, and one message by its own word", async () => {
    await shown(story(5), (at, last) => [
      { from: at[1]!, through: at[2]! - 1 },
      { from: at[3]!, through: last },
    ]);
    const lines = screen
      .getAllByRole("region", { name: "Left out" })
      .map((fold) => fold.textContent);
    expect(lines).toHaveLength(2);
    expect(lines[0]).toContain("1 message left out");
    expect(lines[1]).toContain("2 messages left out");
  });

  it("is the page as it was when nothing is left out", async () => {
    const { container } = await shown(story(2), () => []);
    expect(
      container.querySelectorAll("article.conversation-turn"),
    ).toHaveLength(2);
    expect(screen.queryByRole("region", { name: "Left out" })).toBeNull();
  });
});

// The header, the box and the sentence over it speak of the task as the agent has it: after going back before a refused
// message the header no longer says Failed (story 1).
describe("WEB-U-737 the run that counts is the last one that is in", () => {
  const { frames, at, last } = turns([
    { text: "First" },
    { text: "Second", failed: refused },
  ]);
  const transcript = frames.reduce(apply, emptyTranscript());

  it("is the newest run while it is in, the very same transcript", () => {
    expect(transcript.run.status).toBe("failed");
    expect(counted(transcript, [])).toBe(transcript);
    expect(counted(transcript, [{ from: at[0]!, through: at[1]! - 1 }])).toBe(
      transcript,
    );
  });

  it("is the one before a left-out part, or none", () => {
    const before = counted(transcript, [{ from: at[1]!, through: last }]);
    expect(before.run).toEqual({ id: "run-1", status: "completed" });
    const none = counted(transcript, [{ from: at[0]!, through: last }]);
    expect(none.run).toEqual({ id: null, status: "idle" });
  });

  it("knows which part an event lies in", () => {
    const parts = [
      { from: 4, through: 9 },
      { from: 13, through: 15 },
    ];
    expect([3, 4, 9, 10, 13, 16].map((seq) => partAt(parts, seq))).toEqual([
      null,
      parts[0],
      parts[0],
      null,
      parts[1],
      null,
    ]);
  });
});

// A task of 500 turns: only the line is drawn for the part, whatever its length.
describe("WEB-U-741 a long part", () => {
  it("draws one line for 400 turns until it is opened", async () => {
    const { container } = await shown(story(500), (at) => [
      { from: at[50]!, through: at[450]! - 1 },
    ]);
    expect(
      screen.getByRole("button", { name: /400 messages left out/ }),
    ).toBeVisible();
    expect(
      container.querySelectorAll("article.conversation-turn"),
    ).toHaveLength(100);
    await act(() => Promise.resolve());
  });
});
