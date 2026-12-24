import { cleanup, render, screen } from "@testing-library/react";
import { describe, expect, it } from "vitest";

import type { Event } from "../protocol/generated/protocol";
import { frame, runId } from "../test/frames";
import { settleLazy } from "../test/lazy";

import { apply, emptyTranscript } from "./reducer";
import { TranscriptView } from "./TranscriptView";

const out = (name: string, reason: string): Event => ({
  type: "mcp.server",
  name,
  state: "disabled",
  tools: 0,
  reason,
});

/** A run that goes, after `events` of its start. */
async function page(...events: Event[]) {
  const run: Event[] = [
    { type: "message.user", text: "What is in the ledger?", attachments: [] },
    { type: "run.started", run_id: runId },
    ...events,
  ];
  render(
    <TranscriptView
      transcript={run.reduce(
        (state, event, index) => apply(state, frame(index + 1, event)),
        emptyTranscript(),
      )}
    />,
  );
  await settleLazy();
}
const lines = () =>
  [...document.querySelectorAll(".transcript-notice")].map(
    (line) => line.textContent,
  );

// WEB-U-721 (GW-I-484; found in a joint test on 22 Dec 2026): a connector the agent couldn't use was left out without a
// word, and the agent looked for another way to reach it. The run says it once, in the words a failed call has.
describe("WEB-U-721 a connector the agent can't use", () => {
  it.each([
    ["connector_credential_missing", "Add your credential for ledger", true],
    [
      "connector_credential_rejected",
      "ledger refused your credential: check it or replace it",
      true,
    ],
    [
      "secret_unavailable",
      "ledger has no key set up; ask an administrator to add it",
      false,
    ],
    ["connector_not_allowed", "ledger is not available in this task", false],
    ["connector_timeout", "ledger did not answer in time", false],
    ["connector_unavailable", "ledger could not be reached", false],
  ])("says why, for %s", async (reason, words, linked) => {
    await page(out("ledger", reason));
    expect(lines()).toEqual([words]);
    const link = screen.queryByRole("link", { name: words });
    if (linked) expect(link).toHaveAttribute("href", "/settings/keys");
    else expect(link).toBeNull();
  });

  // As the runtime journals it: with no run of its own, around the run's start.
  it.each(["before", "after"])(
    "says it in the turn it came with, %s the run's start",
    async (when) => {
      const start: Event = { type: "run.started", run_id: runId };
      const reason = out("ledger", "connector_unavailable");
      const events: Event[] = [
        { type: "message.user", text: "Hello", attachments: [] },
        ...(when === "before" ? [reason, start] : [start, reason]),
        { type: "text.delta", text: "The ledger is out." },
        { type: "run.completed", run_id: runId },
      ];
      render(
        <TranscriptView
          transcript={events.reduce(
            (state, event, index) =>
              apply(
                state,
                event === reason
                  ? { ...frame(index + 1, event), run_id: null }
                  : frame(index + 1, event),
              ),
            emptyTranscript(),
          )}
        />,
      );
      await settleLazy();
      expect(lines()).toEqual(["ledger could not be reached"]);
      expect(document.querySelectorAll(".conversation-turn")).toHaveLength(1);
    },
  );

  // As a new sandbox's runtime journals it: it connects its servers before it takes the message it was started for
  // (WEB-U-727; 27 of 27 on a real installation).
  it("says it in the turn of the message that comes next, the first one's or a later one's", async () => {
    const turn = (text: string, run: string): Event[] => [
      { type: "message.user", text, attachments: [] },
      { type: "run.started", run_id: run },
      { type: "text.delta", text: `Answer to ${text}` },
      { type: "run.completed", run_id: run },
    ];
    const events = [
      out("crm", "connector_unavailable"),
      out("ledger", "connector_unavailable"),
      ...turn("one", runId),
      out("ledger", "connector_timeout"),
      ...turn("two", "0192b3a4-5c6d-7e8f-9a0b-1c2d3e4f5a99"),
    ];
    render(
      <TranscriptView
        transcript={events.reduce(
          (state, event, index) => apply(state, frame(index + 1, event)),
          emptyTranscript(),
        )}
      />,
    );
    await settleLazy();
    const turns = [...document.querySelectorAll(".conversation-turn")];
    expect(
      turns.map((shown) => [
        shown.textContent.includes("one"),
        [...shown.querySelectorAll(".transcript-notice")].map(
          (line) => line.textContent,
        ),
      ]),
    ).toEqual([
      [true, ["crm could not be reached", "ledger could not be reached"]],
      [false, ["ledger did not answer in time"]],
    ]);
  });

  it("says nothing of a server in the sandbox, whose codes are its own, or of one that works", async () => {
    await page(out("local-tools", "handshake_timeout"), {
      type: "mcp.server",
      name: "ledger",
      state: "ready",
      tools: 3,
    });
    expect(lines()).toEqual([]);
  });

  it("says each connector once in a run, with its latest reason", async () => {
    await page(
      out("ledger", "connector_unavailable"),
      out("crm", "connector_credential_missing"),
      out("ledger", "connector_timeout"),
    );
    expect(lines()).toEqual([
      "Add your credential for crm",
      "ledger did not answer in time",
    ]);
    cleanup();
  });
});
